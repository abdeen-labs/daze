#if os(macOS)
    import Foundation
    import Testing

    @testable import Daze

    /// Test double that counts update checks while tests drive `UpdateModel` callbacks directly.
    private final class FakeUpdater: Updater {
        var checksAutomatically = true
        private(set) var checks = 0

        func start() {}
        func check() { checks += 1 }
    }

    @MainActor
    struct UpdateModelTests {
        private let updater = FakeUpdater()
        private let update = AvailableUpdate(version: "1.1", notes: ReleaseNotes(markdown: "- New"))

        private func model(resultTime: Duration = .seconds(60)) -> UpdateModel {
            let model = UpdateModel(resultTime: resultTime)
            model.connect(updater)
            model.canCheck = true
            return model
        }

        /// Delivers an available update callback and returns the model's response.
        private func find(_ update: AvailableUpdate, byUser: Bool, in model: UpdateModel)
            -> UpdateAnswer?
        {
            var answer: UpdateAnswer?
            model.found(update, byUser: byUser) { answer = $0 }
            return answer
        }

        @Test(arguments: [true, false]) func aFoundUpdateIsOfferedAfterTheCheckEnds(byUser: Bool) {
            let model = model()
            #expect(find(update, byUser: byUser, in: model) == .later)
            model.finished()
            #expect(model.stage == .available)
            #expect(model.update == update)
        }

        @Test func updatingChecksAgainAndAsksOnlyBeforeRelaunching() {
            let model = model()
            _ = find(update, byUser: false, in: model)
            model.finished()
            model.install()
            #expect(updater.checks == 1)
            model.checking {}
            #expect(model.stage == .downloading(0))

            // A newer version became available after the initial offer.
            let newer = AvailableUpdate(version: "1.2", notes: update.notes)
            #expect(find(newer, byUser: true, in: model) == .install)
            #expect(model.update == newer)

            model.downloading {}
            model.expects(bytes: 1000)
            model.received(bytes: 250)
            #expect(model.stage == .downloading(0.25))
            model.received(bytes: 2000)
            #expect(model.stage == .downloading(1))
            model.preparing()
            var answers: [UpdateAnswer] = []
            model.readyToRelaunch { answers.append($0) }
            #expect(model.stage == .ready)
            #expect(answers.isEmpty)
            model.relaunch()
            model.relaunch()
            #expect(answers == [.install])
        }

        @Test func aClosedOfferComesBackOnlyForANewerVersionOrAUserCheck() {
            let model = model()
            _ = find(update, byUser: false, in: model)
            model.finished()
            model.close()
            #expect(model.stage == .idle)

            #expect(find(update, byUser: false, in: model) == .later)
            #expect(model.stage == .idle)

            model.check()
            _ = find(update, byUser: true, in: model)
            #expect(model.stage == .available)
            model.close()

            _ = find(
                AvailableUpdate(version: "1.2", notes: update.notes), byUser: false, in: model)
            #expect(model.stage == .available)
        }

        @Test func closingAReadyUpdateLeavesItForTheNextQuit() {
            let model = model()
            var answers: [UpdateAnswer] = []
            model.readyToRelaunch { answers.append($0) }
            model.close()
            model.relaunch()
            #expect(answers == [.later])
            #expect(model.stage == .idle)
        }

        @Test func closingStopsADownloadOnce() {
            let model = model()
            var cancellations = 0
            model.downloading { cancellations += 1 }
            model.close()
            model.close()
            // Late download progress callbacks must not reopen the dismissed update banner.
            model.expects(bytes: 100)
            model.received(bytes: 50)
            #expect(cancellations == 1)
            #expect(model.stage == .idle)
        }

        @Test func stoppingAnUpdateMakesTheNextCheckAskAgain() {
            let model = model()
            _ = find(update, byUser: false, in: model)
            model.install()
            model.checking {}
            model.close()
            model.finished()
            model.check()
            #expect(find(update, byUser: true, in: model) == .later)
        }

        @Test func aFailedUpdateIsTriedAgainAsAnUpdate() {
            let model = model()
            _ = find(update, byUser: false, in: model)
            model.install()
            model.failed("Offline")
            model.finished()
            #expect(model.stage == .failed("Offline"))
            model.action?.run()
            #expect(updater.checks == 2)
            #expect(find(update, byUser: true, in: model) == .install)
        }

        @Test func upToDateGoesAwayByItself() async throws {
            let model = model(resultTime: .milliseconds(20))
            model.check()
            model.noUpdateFound()
            model.finished()
            #expect(model.stage == .upToDate)
            for _ in 0..<200 where model.stage != .idle {
                try await Task.sleep(for: .milliseconds(10))
            }
            #expect(model.stage == .idle)
        }

        @Test func checkingAgainKeepsAnUpdateUnderWay() {
            let model = model()
            model.downloading {}
            model.check()
            #expect(updater.checks == 0)
            #expect(model.stage == .downloading(0))
        }
    }

    struct ReleaseNotesTests {
        @Test func readsHeadingsBulletsAndParagraphs() {
            let notes = ReleaseNotes(
                markdown: """
                    Hello
                    there.

                    ### Fixed

                    - Moving an event
                      keeps its **length**.
                    - Second
                    After
                    """)
            #expect(notes.blocks.map(\.kind) == [.paragraph, .heading, .item, .item])
            #expect(
                notes.blocks.map { String($0.text.characters) } == [
                    "Hello there.", "Fixed", "Moving an event keeps its length.", "Second After",
                ])
            #expect(
                notes.blocks[2].text.runs.contains {
                    $0.inlinePresentationIntent == .stronglyEmphasized
                })
        }

        @Test func isEmptyWithoutNotes() {
            #expect(ReleaseNotes(markdown: " \n\n").blocks.isEmpty)
        }
    }
#endif
