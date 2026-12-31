#if os(iOS)
    import DazeFFI
    import SwiftUI
    import Testing
    import UIKit

    @testable import Daze

    /// Drives the actual iPhone editor time fields by sending key input like the number pad.
    @MainActor @Suite(.serialized) struct TimePadTests {
        private let form: EventForm
        private let window: UIWindow

        /// Initializes a form with an event from 9:00 to 10:00.
        init() throws {
            let context = DateContext.test(locale: "en_GB")
            form = EventForm(
                draft: EditorRequest.preview { _ in }.draft, isRecurring: false, calendars: [],
                context: context)
            let day = form.start.day
            form.setStart(WallTime(day: day, minuteOfDay: 9 * 60))
            form.setEnd(WallTime(day: day, minuteOfDay: 10 * 60))
            let scene = try #require(
                UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
            window = UIWindow(windowScene: scene)
            window.rootViewController = UIHostingController(rootView: TimeRangeFields(form: form))
            window.makeKeyAndVisible()
        }

        private func fields() async throws -> [TimePadAnchor] {
            func anchors(under view: UIView) -> [TimePadAnchor] {
                (view as? TimePadAnchor).map { [$0] } ?? view.subviews.flatMap(anchors)
            }
            for _ in 0..<100 {
                window.layoutIfNeeded()
                let found = anchors(under: window)
                if found.count == 2 {
                    return found.sorted {
                        $0.convert($0.bounds, to: window).minX < $1.convert($1.bounds, to: window).minX
                    }
                }
                try await Task.sleep(for: .milliseconds(20))
            }
            Issue.record("Expected two time fields to appear")
            return []
        }

        private func type(_ text: String, into field: TimePadAnchor) async throws {
            for character in text {
                field.insertText(String(character))
                try await Task.sleep(for: .milliseconds(40))
            }
        }

        @Test func aFinishedTimeAppliesAndNextGoesToTheEnd() async throws {
            defer { window.isHidden = true }
            let fields = try await fields()
            #expect(fields[0].becomeFirstResponder())
            try await type("1330", into: fields[0])
            #expect(form.start.minuteOfDay == 13 * 60 + 30)
            #expect(form.end - form.start == 60)
            try await type("\n", into: fields[0])
            #expect(fields[1].isFirstResponder)
            try await type("1500", into: fields[1])
            #expect(form.end.minuteOfDay == 15 * 60)
            #expect(form.start.minuteOfDay == 13 * 60 + 30)
        }

        @Test func thePadTakesUpRoomOnScreen() async throws {
            defer { window.isHidden = true }
            let field = try await fields()[0]
            #expect(field.becomeFirstResponder())
            let pad = try #require(field.inputViewController?.view)
            for _ in 0..<100 where pad.bounds.height < 200 {
                try await Task.sleep(for: .milliseconds(20))
            }
            #expect(pad.window != nil)
            #expect(pad.bounds.height >= 200)
        }

        /// Verifies that tapping "Add event" while the number pad is still open commits the partial time.
        @Test func anUnfinishedTimeCountsOnceTypingEnds() async throws {
            defer { window.isHidden = true }
            let fields = try await fields()
            #expect(fields[0].becomeFirstResponder())
            try await type("11", into: fields[0])
            #expect(form.start.minuteOfDay == 9 * 60)
            endTyping()
            #expect(form.start.minuteOfDay == 11 * 60)
        }
    }
#endif
