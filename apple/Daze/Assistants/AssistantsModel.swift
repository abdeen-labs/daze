#if os(macOS)
    import DazeFFI
    import Foundation

    /// The assistants page's state. The engine doesn't report what assistants do, so the page
    /// asks again while it is open.
    @Observable
    final class AssistantsModel {
        /// Nil until it has loaded.
        private(set) var state: AssistantsView?
        /// Whether the last attempt to load failed.
        private(set) var isUnreadable = false
        let isEnabled = OptimisticValue(false)

        @ObservationIgnored private let commands: SettingsCommands

        init(commands: SettingsCommands) {
            self.commands = commands
        }

        /// Loads again every two seconds until the task is canceled.
        func keepLoading() async {
            while !Task.isCancelled {
                await load()
                try? await Task.sleep(for: .seconds(2), tolerance: .seconds(1))
            }
        }

        /// Shows a failure in the page and not as a notice, which would come back every time.
        func load() async {
            do {
                let loaded = try await commands.engine.run { try $0.assistants() }
                isUnreadable = false
                if state != loaded { state = loaded }
                isEnabled.receive(loaded.isEnabled)
            } catch {
                isUnreadable = true
            }
        }

        func setEnabled(_ enabled: Bool) async {
            await isEnabled.change(to: enabled) {
                await change { try $0.setAssistantsEnabled(enabled: enabled) }
            }
        }

        /// Tries to listen again after another program had the port.
        func tryAgain() async {
            await change { try $0.startAssistants() }
        }

        func setPort(_ port: UInt16) async {
            await change { try $0.setAssistantsPort(port: port) }
        }

        func setAccess(_ access: AssistantAccess, of id: String) async {
            await change { try $0.setAssistantAccess(assistantId: id, access: access) }
        }

        func remove(_ id: String) async {
            await change { try $0.removeAssistant(assistantId: id) }
        }

        @discardableResult
        func setHidden(_ hidden: Bool, calendar id: String) async -> Bool {
            await change {
                try $0.setCalendarHiddenFromAssistants(calendarId: id, hidden: hidden)
            }
        }

        @discardableResult
        func setShared(_ shared: Bool, reminderList id: String) async -> Bool {
            let done = await commands.performReminders(.changeAssistants) {
                try $0.setReminderListSharedWithAssistants(listId: id, shared: shared)
            }
            await load()
            return done != nil
        }

        func clearActivity() async {
            await change { try $0.clearAssistantActivity() }
        }

        /// The port to offer when another program uses the current one.
        nonisolated static func port(after port: UInt16) -> UInt16 {
            port < .max ? port + 1 : 49_152
        }

        /// A port as typed, or nil if it can't be one. The system keeps those below 1024.
        nonisolated static func port(from text: String) -> UInt16? {
            UInt16(text.trimmingCharacters(in: .whitespaces)).flatMap { $0 >= 1024 ? $0 : nil }
        }

        @discardableResult
        private func change(
            _ work: @escaping @Sendable (EngineClient.Engine) throws -> Void
        ) async -> Bool {
            let done = await commands.perform(.changeAssistants, work) != nil
            await load()
            return done
        }
    }

    /// The sheet that adds an assistant: first what it is, then how to connect it.
    @Observable
    final class AddAssistantModel {
        enum Kind: CaseIterable, Hashable {
            case claudeDesktop, claudeCode, other

            fileprivate var name: String {
                switch self {
                case .claudeDesktop: "Claude"
                case .claudeCode: "Claude Code"
                case .other: ""
                }
            }
        }

        var kind = Kind.claudeDesktop {
            didSet { if name == oldValue.name { name = kind.name } }
        }
        var name = Kind.claudeDesktop.name { didSet { failure = nil } }
        var access = AssistantAccess.view
        /// How to connect the added assistant. It holds a key that Daze can't show again, so it
        /// is only ever here and goes away with the sheet.
        private(set) var setup: NewAssistantView?
        private(set) var isWorking = false
        private(set) var failure: String?
        /// Why nothing can be connected to this copy of the app.
        let obstacle: Obstacle?

        @ObservationIgnored private let engine: EngineClient
        @ObservationIgnored private let helper: URL

        enum Obstacle {
            /// macOS runs a downloaded app from a temporary place until it is moved.
            case temporaryPlace
            case noHelper
        }

        init(engine: EngineClient, app: URL = Bundle.main.bundleURL) {
            self.engine = engine
            helper = app.appending(path: "Contents/Helpers/daze-mcp")
            obstacle =
                if app.pathComponents.contains("AppTranslocation") {
                    .temporaryPlace
                } else if !FileManager.default.isExecutableFile(
                    atPath: helper.path(percentEncoded: false))
                {
                    .noHelper
                } else {
                    nil
                }
        }

        var canAdd: Bool {
            obstacle == nil && !isWorking && setup == nil && !name.allSatisfy(\.isWhitespace)
        }

        func add() async {
            guard canAdd else { return }
            isWorking = true
            defer { isWorking = false }
            let (name, access) = (name.trimmingCharacters(in: .whitespacesAndNewlines), access)
            let helper = helper.path(percentEncoded: false)
            do {
                setup = try await engine.run {
                    try $0.addAssistant(name: name, access: access, helperPath: helper)
                }
            } catch {
                failure = UserNotice(error, during: .addAssistant).message
            }
        }
    }
#endif
