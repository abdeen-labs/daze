#if os(macOS)
    import AppKit
    import SwiftUI
    import Testing

    @testable import Daze

    extension EventQueueTests {
        /// Tests the sidebar button with real mouse events because it sits in the title bar,
        /// where the window may intercept clicks.
        @MainActor
        struct SidebarButtonTests {
            @Test func theSameSpotHidesAndShowsTheSidebar() async throws {
                let model = await AppModel.started()
                model.showsAgenda = true
                let size = CGSize(width: 1200, height: 800)
                let window = NSWindow(
                    contentRect: CGRect(origin: CGPoint(x: -20_000, y: -20_000), size: size),
                    styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
                    backing: .buffered, defer: false)
                window.titlebarAppearsTransparent = true
                window.titleVisibility = .hidden
                window.isReleasedWhenClosed = false
                window.alphaValue = 0
                window.orderBack(nil)
                window.contentView = NSHostingView(rootView: MainWindow().environment(model))
                defer { window.close() }

                // Standard window buttons are vertically centered in the header once title bar
                // layout finishes.
                window.contentView?.layoutSubtreeIfNeeded()
                try await Task.sleep(for: .milliseconds(500))
                let close = try #require(window.standardWindowButton(.closeButton))
                let middle = window.frame.height - close.convert(close.bounds, to: nil).midY
                #expect(middle == Theme.Toolbar.height / 2)

                try await click(window)
                #expect(!model.showsAgenda)
                try await click(window)
                #expect(model.showsAgenda)
            }

            private func click(_ window: NSWindow) async throws {
                window.contentView?.layoutSubtreeIfNeeded()
                try await Task.sleep(for: .milliseconds(500))
                let point = CGPoint(
                    x: Theme.Toolbar.sidebarButton + Theme.Control.height / 2,
                    y: window.frame.height - Theme.Toolbar.height / 2)
                for type in [NSEvent.EventType.leftMouseDown, .leftMouseUp] {
                    let event = try #require(
                        NSEvent.mouseEvent(
                            with: type, location: point, modifierFlags: [],
                            timestamp: ProcessInfo.processInfo.systemUptime,
                            windowNumber: window.windowNumber, context: nil, eventNumber: 0,
                            clickCount: 1, pressure: type == .leftMouseDown ? 1 : 0))
                    NSApp.postEvent(event, atStart: false)
                    try await Task.sleep(for: .milliseconds(30))
                }
                try await Task.sleep(for: .milliseconds(100))
            }
        }
    }
#endif
