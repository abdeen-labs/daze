#if os(iOS)
    import DazeFFI
    import SwiftUI
    import Testing
    import UIKit

    @testable import Daze

    /// Inspects the iPhone editor through the accessibility tree as VoiceOver does; controls
    /// inaccessible to VoiceOver are omitted even when rendered visually.
    @MainActor @Suite(.serialized) struct PhoneEditorAccessibilityTests {
        private struct Control: CustomStringConvertible {
            let name: String
            let value: String
            let traits: UIAccessibilityTraits
            var description: String { "“\(name)” “\(value)”" }
        }

        @Test(arguments: [DynamicTypeSize.large, .accessibility5])
        func everyFieldHasANameAndEveryChoiceIsAButton(size: DynamicTypeSize) async throws {
            let model = await AppModel.started()
            let form = EventForm(
                draft: EditorRequest.preview { _ in }.draft, isRecurring: false,
                calendars: model.calendars, context: model.clock.context)
            let calendar = try #require(model.calendar(id: form.calendarID))
            let controls = try await controls(
                of: EventEditorForm(form: form).environment(model), size: size)
            expectButtons(["Cancel", "Add event", "Date"], in: controls)
            expectValues(
                ["Calendar": calendar.name, "Repeat": "Never", "Alert": "Default"], in: controls)
            for name in ["Location", "Notes"] {
                #expect(
                    controls.contains { $0.name == name },
                    "Missing accessibility element \"\(name)\" in \(controls)")
            }
        }

        @Test(arguments: [DynamicTypeSize.large, .accessibility5])
        func everyReminderFieldHasANameAndAValue(size: DynamicTypeSize) async throws {
            let model = await AppModel.started()
            let list = ReminderListView(
                id: "home", title: "Home", color: "#336699", accountId: "icloud",
                account: "iCloud", canEdit: true, isVisible: true, isDefault: true)
            let draft = ReminderDraft(
                id: nil, key: "", listId: "home", title: "Plants", notes: nil, url: nil, due: nil,
                repeat: .none, priority: .none)
            let today = Day(year: 2027, month: 1, day: 13)
            let form = ReminderForm(draft: draft, lists: [list], context: .test(), today: today)
            form.setDay(today)
            form.setMinute(540)
            let controls = try await controls(
                of: ReminderEditorForm(form: form).environment(model), size: size)
            expectButtons(["Cancel", "Add reminder", "Due date", "Due time"], in: controls)
            expectValues(["Repeat": "Never", "List": "Home", "Priority": "None"], in: controls)
            for name in ["Date", "Time"] {
                #expect(
                    controls.contains { $0.name == name },
                    "Missing accessibility element \"\(name)\" in \(controls)")
            }
        }

        private func expectButtons(_ names: [String], in controls: [Control]) {
            #expect(
                !controls.contains { $0.name.isEmpty },
                "Found unlabeled accessibility element in \(controls)")
            for name in names {
                let row = controls.first { $0.name == name }
                #expect(row != nil, "Missing button \"\(name)\" in \(controls)")
                #expect(row?.traits.contains(.button) == true)
                #expect(
                    row?.traits.contains(.image) == false,
                    "Button \"\(name)\" unexpectedly has the .image accessibility trait")
            }
        }

        private func expectValues(_ values: [String: String], in controls: [Control]) {
            expectButtons(Array(values.keys), in: controls)
            for (name, value) in values {
                #expect(controls.first { $0.name == name }?.value == value)
            }
        }

        private func controls(
            of editor: some View, size: DynamicTypeSize
        ) async throws -> [Control] {
            try Self.setAssistiveTechnologyIsRunning(true)
            defer { try? Self.setAssistiveTechnologyIsRunning(false) }
            let scene = try #require(
                UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
            let window = UIWindow(windowScene: scene)
            // Size window tall enough for SwiftUI to instantiate all form rows.
            window.frame = CGRect(x: 0, y: 0, width: 400, height: 4000)
            window.rootViewController = UIHostingController(
                rootView: editor.dynamicTypeSize(size))
            window.isHidden = false
            defer { window.isHidden = true }
            var found: [Control] = []
            // Wait until the accessibility tree count stabilizes across layout passes.
            for _ in 0..<100 {
                window.layoutIfNeeded()
                try await Task.sleep(for: .milliseconds(50))
                let next = Self.controls(under: window)
                if !next.isEmpty, next.count == found.count { return next }
                found = next
            }
            return found
        }

        private static func controls(under element: NSObject) -> [Control] {
            if element.isAccessibilityElement {
                return [
                    Control(
                        name: element.accessibilityLabel ?? "",
                        value: element.accessibilityValue ?? "",
                        traits: element.accessibilityTraits)
                ]
            }
            if let view = element as? UIView, view.isHidden || view.accessibilityElementsHidden {
                return []
            }
            let elements = (element.accessibilityElements ?? []).compactMap { $0 as? NSObject }
            let children = elements.isEmpty ? (element as? UIView)?.subviews ?? [] : elements
            return children.flatMap { controls(under: $0) }
        }

        /// Enables the iOS accessibility flag so SwiftUI materializes accessibility elements.
        private static func setAssistiveTechnologyIsRunning(_ isRunning: Bool) throws {
            typealias Set = @convention(c) (Int32) -> Void
            let library = try #require(dlopen("/usr/lib/libAccessibility.dylib", RTLD_NOW))
            let symbol = try #require(dlsym(library, "_AXSApplicationAccessibilitySetEnabled"))
            unsafeBitCast(symbol, to: Set.self)(isRunning ? 1 : 0)
        }
    }
#endif
