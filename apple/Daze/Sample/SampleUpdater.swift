#if DEBUG && os(macOS)
    import Foundation

    /// Offers a pretend update and goes through every stage of installing it, without a network
    /// request or a relaunch.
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

                    - Search finds events by guest, place, and notes.
                    - The menu bar panel shows **tomorrow** once today is over.

                    ### Fixed

                    - Dragging an event across midnight keeps its length.
                    - Events that repeat on the last day of the month no longer skip February.
                    - A calendar merged into another keeps its alerts.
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
