#if os(macOS)
    import AppKit
    import SwiftUI
    import Testing

    @testable import Daze

    extension EventQueueTests {
        /// Verifies sidebar accessibility elements in a short window where reminders start below the viewport.
        @MainActor
        struct SidebarRemindersTests {
            /// AppKit does not define a constant for the heading accessibility role.
            private static let heading = NSAccessibility.Role(rawValue: "AXHeading")

            @Test func theHeadingIsAButtonOnlyWhileItsRemindersAreBelow() async throws {
                let context = DateContext.test()
                let now = context.date(on: Day(year: 2027, month: 1, day: 13), hour: 9)
                let engine = SampleEngine(today: now, context: context, withReminders: true)
                let model = AppModel(
                    engine: EngineClient { engine }, clock: SystemClock(now: now, context: context),
                    defaults: UserDefaults(suiteName: "dev.abdeen.calendar.tests")!,
                    reminders: RemindersConnection(bridge: nil, state: .connected))
                await model.start()
                setAssistiveTechnologyIsRunning(true)
                defer { setAssistiveTechnologyIsRunning(false) }
                let window = NSWindow(
                    contentRect: CGRect(x: -20_000, y: -20_000, width: 300, height: 440),
                    styleMask: .titled, backing: .buffered, defer: false)
                window.isReleasedWhenClosed = false
                window.alphaValue = 0
                window.contentView = NSHostingView(
                    rootView: AgendaPanel().floatingHost().environment(model))
                window.orderBack(nil)
                defer { window.close() }

                let pinned = try await heading(.button, in: window)
                #expect(text("accessibilityValue", of: pinned) == "8")
                _ = pinned.perform(NSSelectorFromString("accessibilityPerformPress"))
                let settled = try await heading(Self.heading, in: window)
                let frame: NSRect = try #require(value("accessibilityFrame", of: settled))
                #expect(window.frame.contains(frame))
            }

            /// Polls until the "Reminders" heading appears with the expected accessibility role.
            private func heading(
                _ role: NSAccessibility.Role, in window: NSWindow
            ) async throws -> NSObject {
                for _ in 0..<200 {
                    window.contentView?.layoutSubtreeIfNeeded()
                    try await Task.sleep(for: .milliseconds(20))
                    let root = try #require(window.contentView)
                    if let found = element(role, under: root) { return found }
                }
                return try #require(nil, "Missing Reminders heading with accessibility role \(role.rawValue)")
            }

            private func element(_ role: NSAccessibility.Role, under parent: NSObject) -> NSObject? {
                if value("accessibilityRole", of: parent) == role.rawValue,
                    ["accessibilityLabel", "accessibilityTitle", "accessibilityValue"]
                        .contains(where: { text($0, of: parent) == "Reminders" })
                {
                    return parent
                }
                let children: [Any] = value("accessibilityChildren", of: parent) ?? []
                return children.lazy.compactMap { $0 as? NSObject }
                    .compactMap { element(role, under: $0) }.first
            }

            private func text(_ key: String, of element: NSObject) -> String? {
                let found: Any? = value(key, of: element)
                return (found as? NSAttributedString)?.string ?? found as? String
            }

            private func value<Value>(_ key: String, of element: NSObject) -> Value? {
                guard element.responds(to: NSSelectorFromString(key)) else { return nil }
                return element.value(forKey: key) as? Value
            }

            /// Enables the AppKit enhanced UI flag so SwiftUI materializes accessibility elements.
            private func setAssistiveTechnologyIsRunning(_ isRunning: Bool) {
                NSApp.perform(
                    NSSelectorFromString("accessibilitySetValue:forAttribute:"),
                    with: isRunning as NSNumber, with: "AXEnhancedUserInterface")
            }
        }
    }
#endif
