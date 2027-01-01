#if os(iOS)
    import SwiftUI
    import Testing
    import UIKit

    @testable import Daze

    @MainActor
    struct WeekScrollerTests {
        @Observable
        final class Month {
            var height: CGFloat = 480
            var reported: [Day] = []
        }

        private struct Resizing: View {
            let month: Month
            let top: Day

            var body: some View {
                WeekScroller(top: top, requests: 0, onScroll: { month.reported.append($0) }) { week, _ in
                    Text(verbatim: "\(week)")
                }
                .frame(height: month.height)
            }
        }

        /// Verifies that animated container height changes do not trigger `onScroll` callbacks.
        @Test func aChangeOfHeightIsNotTakenForScrolling() async throws {
            let scene = try #require(
                UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
            let month = Month()
            let window = UIWindow(windowScene: scene)
            window.frame = CGRect(x: 0, y: 0, width: 375, height: 667)
            window.rootViewController = UIHostingController(
                rootView: Resizing(month: month, top: Day(year: 2026, month: 12, day: 27)))
            window.isHidden = false
            defer { window.isHidden = true }
            for height: CGFloat in [420, 240, 560] {
                try await Task.sleep(for: .milliseconds(200))
                withAnimation(.smooth(duration: 0.3)) { month.height = height }
            }
            // Exceeds the scroller's settle debounce window.
            try await Task.sleep(for: .milliseconds(1000))
            #expect(month.reported.isEmpty)
        }
    }
#endif
