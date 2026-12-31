#if os(iOS)
    import BackgroundTasks

    /// Hands Daze's one app refresh task to `BackgroundRefresh`.
    final class SystemRefreshScheduler: RefreshScheduler {
        /// The task that `PhoneInfo.plist` permits, which is named after the build's bundle ID.
        static let identifier: String? = {
            let key = "BGTaskSchedulerPermittedIdentifiers"
            return (Bundle.main.object(forInfoDictionaryKey: key) as? [String])?.first
        }()

        func register(_ action: @escaping @MainActor (any RefreshRun) -> Void) {
            guard let identifier = Self.identifier else { return }
            BGTaskScheduler.shared.register(forTaskWithIdentifier: identifier, using: .main) {
                action(SystemRefreshRun($0))
            }
        }

        func submit(earliest: Date) async throws {
            guard let identifier = Self.identifier else { return }
            try await Self.submit(identifier, earliest: earliest)
        }

        /// Off the main thread, as the system asks.
        @concurrent private static func submit(_ identifier: String, earliest: Date) async throws {
            let request = BGAppRefreshTaskRequest(identifier: identifier)
            request.earliestBeginDate = earliest
            try await BGTaskScheduler.shared.submitTaskRequest(request)
        }
    }

    private final class SystemRefreshRun: RefreshRun {
        private let task: BGTask

        init(_ task: BGTask) { self.task = task }

        func onExpiration(_ action: @escaping @MainActor () -> Void) {
            // The system doesn't say which thread it calls this on.
            task.expirationHandler = { @Sendable in
                Task { @MainActor in action() }
            }
        }

        func complete(success: Bool) { task.setTaskCompleted(success: success) }
    }
#endif
