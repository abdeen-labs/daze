import DazeFFI
import Foundation

#if os(macOS)
    import AppKit
#endif

/// Shows the engine's pending alerts as notifications, each once and on time, and carries
/// the person's answers back.
///
/// **Design.** Daze posts every notification itself at the moment it is due. Nothing is handed
/// to the system ahead of time. So quitting Daze stops its alerts, as the spec asks, and a
/// crash or a force quit can't leave behind notifications for events that were since edited
/// or deleted. There is no limit of 64 to manage, and the engine learns that an alert was
/// shown as it happens. The price is that alerts depend on Daze running: after a crash they
/// wait for the next launch, which shows those whose event isn't over.
///
/// - One loop does all the work (`plan()`), so plans never overlap. It asks the engine what is
///   pending, lets `AlertPlan` decide, posts what is due, and sets one wall-clock timer for
///   the next alert. Between those moments nothing runs.
/// - It plans again on every engine change, wake from sleep, clock, date or zone change, and
///   when Daze becomes active. Requests in quick succession become one plan.
/// - An alert is claimed in the engine before it is posted, so a crash in between loses that
///   one alert rather than showing it twice.
@Observable
final class AlertScheduler {
    /// Whether the system lets Daze show notifications.
    private(set) var permission = AlertPermission.unavailable
    /// The next alert to come, within a week.
    private(set) var next: AlertView?
    /// The last thing that went wrong, until the same kind of thing works again.
    var lastError: UserNotice? { answerError ?? showError }

    private var showError: UserNotice?
    private var answerError: UserNotice?

    /// Opens an event the person clicked in a notification, or just the app for a summary.
    @ObservationIgnored var onOpen: (AlertTarget?) -> Void = { _ in }

    @ObservationIgnored private let engine: EngineClient
    @ObservationIgnored private let environment: Environment
    @ObservationIgnored private var isStarted = false
    @ObservationIgnored private var needsPlan = false
    @ObservationIgnored private var planning: Task<Void, Never>?
    @ObservationIgnored private var observers: [Task<Void, Never>] = []
    @ObservationIgnored private var hasAskedPermission = false
    /// Claimed notifications the system refused, with the number of tries so far.
    @ObservationIgnored private var unsent: [(notice: AlertNotice, tries: Int)] = []
    @ObservationIgnored private var failures = 0

    /// What the scheduler needs from the world. Tests replace all of it.
    struct Environment {
        var center: any AlertCenter
        var clock: any AlertClock
        var dates: () -> DateContext = { .current }
        var isAppActive: () -> Bool = { false }
        /// Whether this launch may show the system's permission request.
        var mayAskPermission = false
        /// How long to wait for more changes before planning.
        var coalescing = Duration.milliseconds(150)
        /// Moments, besides engine changes, that call for a new plan.
        var systemEvents: [(NotificationCenter, Notification.Name)] = []
    }

    init(engine: EngineClient, environment: Environment = .forThisLaunch()) {
        self.engine = engine
        self.environment = environment
        // From the start, not from `start()`: an answer can be what launched Daze.
        environment.center.onResponse = { [weak self] response, target in
            await self?.respond(response, to: target)
        }
    }

    isolated deinit {
        observers.forEach { $0.cancel() }
        planning?.cancel()
    }

    /// Called once, after the engine has opened.
    func start() {
        guard !isStarted else { return }
        isStarted = true
        observers = environment.systemEvents.map { center, name in
            Task { [weak self] in
                for await _ in center.notifications(named: name).map({ _ in }) {
                    self?.alertsMayHaveChanged()
                }
            }
        }
        requestPlan(after: .zero)
    }

    /// Called when the engine reports an alert change and when the clock, date or time zone
    /// changes. Calls in quick succession lead to one new plan.
    func alertsMayHaveChanged() {
        requestPlan(after: environment.coalescing)
    }

    /// Takes notifications away whose alerts were dismissed on another device.
    func withdraw(_ alertIDs: [String]) {
        environment.center.withdraw(alertIDs)
        unsent.removeAll { alertIDs.contains($0.notice.id) }
    }

    /// Waits until no plan is running or requested.
    func settle() async {
        while let planning { await planning.value }
    }

    // MARK: Planning

    private func requestPlan(after delay: Duration) {
        guard isStarted else { return }
        needsPlan = true
        guard planning == nil else { return }
        planning = Task { [weak self] in
            if delay > .zero { try? await Task.sleep(for: delay) }
            while let self, self.needsPlan, !Task.isCancelled {
                self.needsPlan = false
                await self.plan()
            }
            self?.planning = nil
        }
    }

    /// How far ahead one plan looks. A week is enough to show the next alert in the menu.
    nonisolated private static let horizonMs: Int64 = 7 * 86_400_000
    nonisolated private static let batch: UInt32 = 200

    private func plan() async {
        let center = environment.center
        permission = await center.permission()
        guard permission != .unavailable else { return }
        await sendUnsent()

        let nowMs = environment.clock.now.ms
        let horizonMs = nowMs + Self.horizonMs
        let displayed = await center.displayed()
        do {
            let (pending, starts) = try await engine.run { engine in
                (
                    try engine.pendingAlerts(fromMs: nowMs, toMs: horizonMs, limit: Self.batch),
                    Self.starts(of: displayed, engine)
                )
            }
            let plan = AlertPlan(
                nowMs: nowMs, horizonMs: horizonMs, pending: pending, displayed: displayed,
                starts: starts, canShow: permission.canShow)
            if !plan.withdraw.isEmpty { center.withdraw(plan.withdraw) }
            next = plan.next
            let claimed = try await deliver(plan)
            // A full batch can hide later alerts behind overdue ones.
            if claimed, pending.count == Int(Self.batch) { needsPlan = true }
            failures = 0
            if unsent.isEmpty { showError = nil }
            wake(atMs: unsent.isEmpty ? plan.wakeMs : min(plan.wakeMs, nowMs + 5_000))
            askPermissionIfSensible(pending, nowMs: nowMs)
        } catch {
            // The engine's error is already in the log. Try again soon, then less often.
            showError = UserNotice(error, during: .showAlerts)
            failures += 1
            wake(atMs: environment.clock.now.ms + Int64(min(300, 5 << min(failures, 6))) * 1_000)
        }
    }

    private func wake(atMs ms: Int64) {
        environment.clock.wake(at: Date(ms: ms)) { [weak self] in
            self?.requestPlan(after: .zero)
        }
    }

    // MARK: Delivering

    /// Claims everything due in the engine and posts what this claim won. Returns whether it
    /// won anything.
    private func deliver(_ plan: AlertPlan) async throws -> Bool {
        let due = plan.show + plan.summarize + plan.skip
        guard !due.isEmpty else { return false }
        let nowMs = environment.clock.now.ms
        let ids = due.map(\.id)
        let claimed = try await engine.run { try Self.claim(ids, nowMs: nowMs, $0) }

        let summarized = plan.summarize.filter { claimed.contains($0.id) }
        var notices = plan.show.filter { claimed.contains($0.id) }
            .map { AlertNotice($0, nowMs: nowMs, in: environment.dates()) }
        if !summarized.isEmpty {
            notices.insert(AlertNotice(summarizing: summarized, nowMs: nowMs), at: 0)
        }
        for notice in notices { await send(notice, tries: 0) }
        return !claimed.isEmpty
    }

    /// Marks alerts delivered and returns the ones that weren't before. An alert that was
    /// edited away or handled elsewhere since the plan was made isn't among them.
    ///
    /// The engine decides who won an alert. Checking that it is still pending is for the
    /// edited ones: marking an alert whose event has moved would silence it at its new time.
    nonisolated private static func claim(
        _ ids: [String], nowMs: Int64, _ engine: EngineClient.Engine
    ) throws -> Set<String> {
        let pending = Set(
            try engine.pendingAlerts(fromMs: nowMs, toMs: nowMs + 1, limit: .max).map(\.id))
        var claimed: Set<String> = []
        for id in ids where pending.contains(id) {
            do {
                if try engine.markAlertDelivered(alertId: id) { claimed.insert(id) }
            } catch where !claimed.isEmpty {
                // Show the ones already claimed. The rest are still pending for the next plan.
                break
            }
        }
        return claimed
    }

    private func send(_ notice: AlertNotice, tries: Int) async {
        do {
            try await environment.center.post(notice)
            answerError = nil
        } catch {
            showError = UserNotice(error, during: .showAlerts)
            if tries < 3 { unsent.append((notice, tries + 1)) }
        }
    }

    private func sendUnsent() async {
        let waiting = unsent
        unsent = []
        for (notice, tries) in waiting { await send(notice, tries: tries) }
    }

    /// When the events behind these notifications start now. Leaves out deleted ones.
    nonisolated private static func starts(
        of targets: [AlertTarget], _ engine: EngineClient.Engine
    ) -> [String: Int64] {
        var starts: [String: Int64] = [:]
        for target in targets {
            do {
                let detail = try engine.eventDetail(eventId: target.eventID, key: target.key)
                if detail.status != .cancelled { starts[target.alertID] = detail.startMs }
            } catch DazeError.NotFound {
                continue
            } catch {
                // Not knowing is no reason to take a notification away.
                starts[target.alertID] = target.startMs
            }
        }
        return starts
    }

    // MARK: Permission

    /// Asks when there is something to alert about and the person is using Daze, or at the
    /// latest when the first alert is due. Never at a bare first launch.
    private func askPermissionIfSensible(_ pending: [AlertView], nowMs: Int64) {
        guard permission == .notAsked, environment.mayAskPermission, !hasAskedPermission,
            !pending.isEmpty,
            environment.isAppActive() || pending.contains(where: { $0.fireAtMs <= nowMs })
        else { return }
        hasAskedPermission = true
        // Not part of the plan: the person can take as long as they like to answer.
        Task { [weak self, center = environment.center] in
            do {
                try await center.requestPermission()
            } catch {
                self?.showError = UserNotice(error, during: .showAlerts)
            }
            self?.alertsMayHaveChanged()
        }
    }

    // MARK: Answers

    /// Works before `start()` too: the first call opens the engine.
    func respond(_ response: AlertResponse, to target: AlertTarget?) async {
        guard let target else {
            if response == .open { onOpen(nil) }
            return
        }
        let nowMs = environment.clock.now.ms
        switch response {
        case .open:
            onOpen(target)
        case .dismiss:
            await answer { try $0.dismissAlert(alertId: target.alertID) }
        case .snooze(let minutes):
            await snooze(target, untilMs: nowMs + Int64(minutes) * 60_000)
        case .snoozeUntilStart:
            await snooze(target, untilMs: max(target.startMs, nowMs))
        }
    }

    private func snooze(_ target: AlertTarget, untilMs: Int64) async {
        await answer {
            try $0.snoozeAlert(
                alertId: target.alertID, eventId: target.eventID, key: target.key,
                untilMs: untilMs)
        }
    }

    private func answer(_ work: @escaping @Sendable (EngineClient.Engine) throws -> Void) async {
        do {
            try await engine.run(work)
            answerError = nil
        } catch {
            answerError = UserNotice(error, during: .answerAlert)
        }
        // The engine reports the change, but nobody listens yet when this is a launch.
        alertsMayHaveChanged()
    }
}

extension AlertScheduler.Environment {
    /// The real thing on the Mac. Tests, previews, sample runs and the iPhone deliver nothing;
    /// the iPhone's alerts are in `PushedAlerts`.
    static func forThisLaunch() -> Self {
        #if os(macOS)
            // A notification about a made-up event outlives the sample run, and closing it
            // makes the system start Daze on the person's own calendars.
            let isSampleRun = UserDefaults.standard.bool(forKey: "DazeSampleData")
            guard !EngineBootstrap.isAutomated, !isSampleRun else {
                return Self(center: SilentAlertCenter(), clock: WallClock())
            }
            return Self(
                center: SystemAlertCenter(), clock: WallClock(),
                isAppActive: { NSApp.isActive },
                mayAskPermission: true,
                systemEvents: [
                    (NSWorkspace.shared.notificationCenter, NSWorkspace.didWakeNotification),
                    // Also how a change in System Settings gets noticed.
                    (.default, NSApplication.didBecomeActiveNotification),
                ])
        #else
            Self(center: SilentAlertCenter(), clock: WallClock())
        #endif
    }
}
