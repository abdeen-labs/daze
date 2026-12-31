import DazeFFI
import Foundation

#if os(macOS)
    import AppKit
#endif

/// Delivers engine alerts on macOS at their exact fire times and forwards user notification actions
/// back to the engine.
///
/// **Design.** Daze posts each notification on demand instead of pre-scheduling with the system.
/// Quitting Daze stops alerts cleanly, crashes cannot leave stale scheduled notifications for edited
/// or deleted events, there is no 64-notification system limit, and the engine tracks delivery
/// directly. After a crash, remaining alerts for events still in progress or upcoming fire on next
/// launch.
///
/// - A single serialized loop (`plan()`) avoids overlapping plans: it queries pending alerts, builds
///   an `AlertPlan`, posts due notices, and schedules one wall-clock timer for the next fire time.
/// - Replans on engine changes, system wake, clock/date/time zone changes, and app activation,
///   coalescing bursts into a single pass.
/// - Alerts are claimed in the engine before posting so a crash between claiming and posting never
///   causes duplicate delivery.
@Observable
final class AlertScheduler {
    /// Current notification authorization state.
    private(set) var permission = AlertPermission.unavailable
    /// Next scheduled alert within the lookahead horizon.
    private(set) var next: AlertView?
    /// Most recent delivery or response error, cleared once the operation succeeds.
    var lastError: UserNotice? { answerError ?? showError }

    private var showError: UserNotice?
    private var answerError: UserNotice?

    /// Opens the event tapped in a notification, or activates the app for a summary notification.
    @ObservationIgnored var onOpen: (AlertTarget?) -> Void = { _ in }
    /// Opens the video call for an event when the user chooses "Join" on a notification.
    @ObservationIgnored var onJoin: (ConferenceView) -> Void = { _ in }

    @ObservationIgnored private let engine: EngineClient
    @ObservationIgnored private let environment: Environment
    @ObservationIgnored private var isStarted = false
    @ObservationIgnored private var needsPlan = false
    @ObservationIgnored private var planning: Task<Void, Never>?
    @ObservationIgnored private var observers: [Task<Void, Never>] = []
    @ObservationIgnored private var hasAskedPermission = false
    /// Claimed notifications that failed to post, paired with retry counts.
    @ObservationIgnored private var unsent: [(notice: AlertNotice, tries: Int)] = []
    @ObservationIgnored private var failures = 0

    /// Injectable dependencies replaced in unit tests.
    struct Environment {
        var center: any AlertCenter
        var clock: any AlertClock
        var dates: () -> DateContext = { .current }
        var isAppActive: () -> Bool = { false }
        /// Whether this launch is allowed to prompt for notification authorization.
        var mayAskPermission = false
        /// Coalescing delay before replanning after changes.
        var coalescing = Duration.milliseconds(150)
        /// System notifications that trigger a replan.
        var systemEvents: [(NotificationCenter, Notification.Name)] = []
    }

    init(engine: EngineClient, environment: Environment = .forThisLaunch()) {
        self.engine = engine
        self.environment = environment
        // Register immediately rather than in `start()` because a notification action may launch Daze.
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

    /// Called on engine alert changes and clock, date, or time zone updates. Rapid calls coalesce
    /// into a single replan.
    func alertsMayHaveChanged() {
        requestPlan(after: environment.coalescing)
    }

    /// Withdraws delivered notifications whose alerts were dismissed on another device.
    func withdraw(_ alertIDs: [String]) {
        environment.center.withdraw(alertIDs)
        unsent.removeAll { alertIDs.contains($0.notice.id) }
    }

    /// Waits until all queued planning passes complete.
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

    /// Lookahead window (7 days) so the menu bar can show the next upcoming alert.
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
            // Engine errors are already logged; back off exponentially on repeated failures.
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

    /// Claims due alerts in the engine and posts the claimed notifications. Returns true if any
    /// alerts were claimed.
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

    /// Marks pending alerts as delivered, returning the IDs newly claimed.
    ///
    /// Verifying each ID is still pending prevents silencing an alert whose event was rescheduled
    /// since the plan was built.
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

    /// Current start times for displayed notifications, omitting deleted or canceled events.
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
                // Preserve the notification on transient read errors.
                starts[target.alertID] = target.startMs
            }
        }
        return starts
    }

    // MARK: Permission

    /// Requests notification permission once pending alerts exist and the app is active (or an
    /// alert is due), avoiding prompts on an empty first launch.
    private func askPermissionIfSensible(_ pending: [AlertView], nowMs: Int64) {
        guard permission == .notAsked, environment.mayAskPermission, !hasAskedPermission,
            !pending.isEmpty,
            environment.isAppActive() || pending.contains(where: { $0.fireAtMs <= nowMs })
        else { return }
        hasAskedPermission = true
        // Prompt asynchronously so planning does not block on the user's response.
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
        case .join:
            await join(target)
        }
    }

    /// Fetches the latest conference link from the engine in case it changed after the notification fired.
    private func join(_ target: AlertTarget) async {
        let detail = try? await engine.run {
            try $0.eventDetail(eventId: target.eventID, key: target.key)
        }
        guard let conference = detail?.conference else {
            onOpen(target)
            return
        }
        onJoin(conference)
        await answer { try $0.dismissAlert(alertId: target.alertID) }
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
        // Engine notifications aren't observed yet if a notification action launched the app.
        alertsMayHaveChanged()
    }
}

extension AlertScheduler.Environment {
    /// Live macOS environment. Tests, previews, sample runs, and iOS use `SilentAlertCenter`
    /// (iOS alerts are handled by `PushedAlerts`).
    static func forThisLaunch() -> Self {
        #if os(macOS)
            // Avoid posting sample notifications that outlive the sample run and could relaunch Daze
            // against the user's real calendars when dismissed.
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
