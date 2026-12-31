import DazeFFI
import SwiftUI
import Testing

@testable import Daze

/// Tests that validation errors and save failures scroll the offending field or banner into view.
@MainActor
struct ProblemRevealTests {
    @Test func savingScrollsToAProblemBelow() async throws {
        let bench = await GoogleBench()
        let form = critique(bench)
        let editor = try await Editor(EventEditorForm(form: form).environment(bench.model))
        defer { editor.close() }
        form.attachments.newLink = "room 4"
        try await editor.settle()
        #expect(try !editor.shows("room 4"), "Field should initially be scrolled out of view")
        #expect(form.checkForSaving() == .attachments)
        try await editor.settle()
        #expect(try editor.shows("room 4"))
        // Scroll away and retry saving with the same validation error.
        try editor.scroll(to: 0)
        try await editor.settle()
        #expect(try !editor.shows("room 4"))
        #expect(form.checkForSaving() == .attachments)
        try await editor.settle()
        #expect(try editor.shows("room 4"))
    }

    @Test func aFailedSaveScrollsUpToItsMessage() async throws {
        let bench = await GoogleBench()
        let form = critique(bench)
        let editor = try await Editor(EventEditorForm(form: form).environment(bench.model))
        defer { editor.close() }
        try editor.scroll(to: 300)
        try await editor.settle()
        #expect(try editor.offset > 200)
        form.saveFailed(DazeError.NotFound(message: ""), scope: .allEvents)
        try await editor.settle()
        #expect(try editor.offset < 20)
    }

    @Test func aProblemInSightDoesNotMoveTheForm() async throws {
        let bench = await GoogleBench()
        let form = critique(bench)
        let editor = try await Editor(EventEditorForm(form: form).environment(bench.model))
        defer { editor.close() }
        form.attachments.newLink = "room 4"
        #expect(form.checkForSaving() == .attachments)
        try await editor.settle()
        let offset = try editor.offset
        #expect(form.checkForSaving() == .attachments)
        try await editor.settle()
        #expect(try abs(editor.offset - offset) < 1)
    }

    @Test func theReminderEditorScrollsToo() async throws {
        let model = await AppModel.started()
        let list = ReminderListView(
            id: "home", title: "Home", color: "#336699", accountId: "icloud", account: "iCloud",
            canEdit: true, isVisible: true, isDefault: true)
        let draft = ReminderDraft(
            id: nil, key: "", listId: "home", title: "Plants", notes: nil, url: nil, due: nil,
            repeat: .none, priority: .none)
        let form = ReminderForm(
            draft: draft, lists: [list], context: .test(),
            today: Day(year: 2027, month: 1, day: 13))
        let editor = try await Editor(
            ReminderEditorForm(form: form).environment(model), height: 260)
        defer { editor.close() }
        form.link = "room 4"
        try await editor.settle()
        #expect(try !editor.shows("room 4"), "Field should initially be scrolled out of view")
        #expect(form.checkForSaving() == .link)
        try await editor.settle()
        #expect(try editor.shows("room 4"))
    }

    /// Loads a recurring event with guests and an attachment to produce a scrollable form.
    private func critique(_ bench: GoogleBench) -> EventForm {
        let (id, key) = ("g-critique", "2027-01-13")
        return EventForm(
            draft: try! bench.engine.draftForEditing(eventId: id, key: key),
            existing: .init(
                detail: try! bench.engine.eventDetail(eventId: id, key: key),
                more: try! bench.engine.eventMore(eventId: id, key: key)),
            isRecurring: true, calendars: bench.model.calendars, context: .test())
    }

    #if os(macOS)
        private typealias PlatformView = NSView
        private typealias PlatformScrollView = NSScrollView
        private typealias PlatformTextField = NSTextField
    #else
        private typealias PlatformView = UIView
        private typealias PlatformScrollView = UIScrollView
        private typealias PlatformTextField = UITextField
    #endif

    /// Hosts an editor view in a hidden off-screen window for scroll testing.
    @MainActor private struct Editor {
        #if os(macOS)
            private let window: NSWindow
            private var root: NSView { window.contentView! }
        #else
            private let window: UIWindow
            private var root: UIView { window }
        #endif

        /// Creates a window intentionally shorter than the form content to force scrolling.
        init(_ view: some View, height: CGFloat = 420) async throws {
            let size = CGSize(width: 480, height: height)
            let sized = view.frame(width: size.width, height: size.height)
            #if os(macOS)
                window = NSWindow(
                    contentRect: CGRect(origin: CGPoint(x: -20_000, y: -20_000), size: size),
                    styleMask: .borderless, backing: .buffered, defer: false)
                window.isReleasedWhenClosed = false
                window.alphaValue = 0
                window.orderBack(nil)
                window.contentView = NSHostingView(rootView: sized)
            #else
                let scene = try #require(
                    UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
                window = UIWindow(windowScene: scene)
                window.rootViewController = UIHostingController(rootView: sized)
                window.isHidden = false
            #endif
            try await settle()
        }

        func close() {
            #if os(macOS)
                window.close()
            #else
                window.isHidden = true
            #endif
        }

        func settle() async throws { try await Task.sleep(for: .milliseconds(700)) }

        var offset: CGFloat {
            get throws {
                #if os(macOS)
                    try scrollView.contentView.bounds.minY
                #else
                    try scrollView.contentOffset.y
                #endif
            }
        }

        func scroll(to y: CGFloat) throws {
            #if os(macOS)
                try scrollView.contentView.scroll(to: CGPoint(x: 0, y: y))
                try scrollView.reflectScrolledClipView(scrollView.contentView)
            #else
                try scrollView.setContentOffset(CGPoint(x: 0, y: y), animated: false)
            #endif
        }

        /// Whether the text field with this text is entirely inside the scroll view.
        func shows(_ text: String) throws -> Bool {
            let field = try #require(
                Self.all(PlatformTextField.self, in: root).first { Self.text(of: $0) == text })
            let scroll = try scrollView
            let frame = field.convert(field.bounds, to: root)
            return scroll.convert(scroll.bounds, to: root).insetBy(dx: -1, dy: -1).contains(frame)
        }

        /// Returns the form's primary scroll view (the tallest scroll view in the hierarchy).
        private var scrollView: PlatformScrollView {
            get throws {
                try #require(
                    Self.all(PlatformScrollView.self, in: root).max { $0.bounds.height < $1.bounds.height })
            }
        }

        private static func text(of field: PlatformTextField) -> String {
            #if os(macOS)
                field.stringValue
            #else
                field.text ?? ""
            #endif
        }

        private static func all<V: PlatformView>(_: V.Type, in view: PlatformView) -> [V] {
            ((view as? V).map { [$0] } ?? []) + view.subviews.flatMap { all(V.self, in: $0) }
        }
    }
}
