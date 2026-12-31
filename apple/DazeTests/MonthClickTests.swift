#if os(macOS)
    import AppKit
    import SwiftUI
    import Testing

    @testable import Daze

    extension EventQueueTests {
        /// Tests month-cell hit testing with synthetic `NSEvent` clicks, since behavior depends on click location within the cell.
        @MainActor
        struct MonthClickTests {
            private static let size = CGSize(width: 1400, height: 900)

            @Test func theDayNumberOpensTheDay() async throws {
                let model = try await doubleClick(x: 18, y: 15)
                #expect(model.viewMode == .day)
                #expect(model.visibleDays == Self.day..<Self.day + 1)
                #expect(model.editorRequest == nil)
            }

            @Test func theRestOfTheCellMakesAnEvent() async throws {
                let model = try await doubleClick(x: 150, y: 15)
                #expect(await model.wait { $0.editorRequest != nil })
                #expect(model.viewMode == .month)
            }

            /// A Tuesday in the third week shown.
            private static let day = Day(year: 2027, month: 1, day: 12)

            /// Double-clicks a point in the day's cell, measured from the cell's top left corner.
            private func doubleClick(x: CGFloat, y: CGFloat) async throws -> AppModel {
                let model = await AppModel.started()
                let host = NSHostingView(
                    rootView: CalendarContentView()
                        .frame(width: Self.size.width, height: Self.size.height)
                        .environment(model))
                // AppKit only dispatches mouse events to ordered-in windows, so host the view in a transparent off-screen window.
                let window = NSWindow(
                    contentRect: CGRect(origin: CGPoint(x: -20_000, y: -20_000), size: Self.size),
                    styleMask: .borderless, backing: .buffered, defer: false)
                window.isReleasedWhenClosed = false
                window.alphaValue = 0
                window.orderBack(nil)
                window.contentView = host
                defer { window.close() }
                host.layoutSubtreeIfNeeded()
                try await Task.sleep(for: .milliseconds(200))

                let index = model.visibleDays.lowerBound.distance(to: Self.day)
                let header = host.bounds.height - Self.rowsHeight(in: host)
                let row = Self.rowsHeight(in: host) / CGFloat(MonthScroll.rows)
                let point = CGPoint(
                    x: CGFloat(index % 7) * Self.size.width / 7 + x,
                    y: Self.size.height - header - CGFloat(index / 7) * row - y)
                for count in 1...2 {
                    for type in [NSEvent.EventType.leftMouseDown, .leftMouseUp] {
                        let event = try #require(
                            NSEvent.mouseEvent(
                                with: type, location: point, modifierFlags: [],
                                timestamp: ProcessInfo.processInfo.systemUptime,
                                windowNumber: window.windowNumber, context: nil, eventNumber: 0,
                                clickCount: count, pressure: type == .leftMouseDown ? 1 : 0))
                        NSApp.postEvent(event, atStart: false)
                        try await Task.sleep(for: .milliseconds(30))
                    }
                }
                try await Task.sleep(for: .milliseconds(100))
                return model
            }

            /// Height of the scrollable week rows below the weekday header.
            private static func rowsHeight(in view: NSView) -> CGFloat {
                func scrollView(in view: NSView) -> NSScrollView? {
                    view as? NSScrollView ?? view.subviews.lazy.compactMap(scrollView).first
                }
                return scrollView(in: view)?.frame.height ?? 0
            }
        }
    }
#endif
