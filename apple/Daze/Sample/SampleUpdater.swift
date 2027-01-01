#if DEBUG && os(macOS)
    import Foundation

    /// Mock `Updater` that simulates the full update lifecycle without network requests or
    /// relaunching.
    final class SampleUpdater: Updater {
        var checksAutomatically = true
        private weak var model: UpdateModel?
        private var work: Task<Void, Never>?

        init(reportingTo model: UpdateModel) { self.model = model }

        static let update = AvailableUpdate(
            version: "1.1",
            notes: ReleaseNotes(
                markdown: """
                    ### Added

                    - Search matches events by guest, location, and notes.
                    - The menu bar panel shows **tomorrow** after today’s events end.

                    ### Fixed

                    - Dragging an event across midnight keeps its duration.
                    - Events that repeat on the last day of the month no longer skip February.
                    - Merged calendars preserve their alerts.
                    """))

        func start() {
            model?.canCheck = true
            model?.found(Self.update, byUser: false) { _ in }
        }

        func check() {
            run { [self] in
                model?.checking(cancel: cancel)
                try await Task.sleep(for: .seconds(1))
                model?.found(Self.update, byUser: true) { [self] answer in
                    if answer == .install { download() }
                }
                if model?.stage == .available { model?.finished() }
            }
        }

        private func download() {
            run { [self] in
                model?.downloading(cancel: cancel)
                model?.expects(bytes: 100)
                for _ in 0..<50 {
                    try await Task.sleep(for: .milliseconds(80))
                    model?.received(bytes: 2)
                }
                model?.preparing()
                try await Task.sleep(for: .seconds(1))
                model?.readyToRelaunch { [self] answer in
                    if answer == .install { install() } else { model?.finished() }
                }
            }
        }

        private func install() {
            run { [self] in
                model?.installing()
                try await Task.sleep(for: .seconds(2))
                model?.finished()
            }
        }

        private func cancel() {
            work?.cancel()
            model?.finished()
        }

        private func run(_ steps: @escaping () async throws -> Void) {
            work = Task { try? await steps() }
        }
    }
#endif
