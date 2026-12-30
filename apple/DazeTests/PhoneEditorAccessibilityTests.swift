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
            let traits: UIAccessibilityTraits
            var description: String { "“\(name)”" }
        }

        @Test(arguments: [DynamicTypeSize.large, .accessibility5])
        func everyFieldHasANameAndEveryChoiceIsAButton(size: DynamicTypeSize) async throws {
            let model = await AppModel.started()
            let form = EventForm(
                draft: EditorRequest.preview { _ in }.draft, isRecurring: false,
                calendars: model.calendars, context: model.clock.context)
            let calendar = try #require(model.calendar(id: form.calendarID))
            let controls = try await controls(of: form, in: model, size: size)
            #expect(!controls.contains { $0.name.isEmpty }, "Without a name among \(controls)")
            for name in ["Cancel", "Add event", "Date", calendar.name, "Never", "Default"] {
                let row = controls.first { $0.name == name }
                #expect(row != nil, "No \(name) among \(controls)")
                #expect(row?.traits.contains(.button) == true)
                #expect(row?.traits.contains(.image) == false, "\(name) reads as a picture")
            }
        }

        private func controls(
            of form: EventForm, in model: AppModel, size: DynamicTypeSize
        ) async throws -> [Control] {
            try Self.setAssistiveTechnologyIsRunning(true)
            defer { try? Self.setAssistiveTechnologyIsRunning(false) }
            let scene = try #require(
                UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
            let window = UIWindow(windowScene: scene)
            // Tall enough for the form to make all of its rows.
            window.frame = CGRect(x: 0, y: 0, width: 400, height: 4000)
            window.rootViewController = UIHostingController(
                rootView: EventEditorForm(form: form).environment(model).dynamicTypeSize(size))
            window.isHidden = false
            defer { window.isHidden = true }
            var found: [Control] = []
            // The tree fills in over a few updates. Take it once it stops growing.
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
                    Control(name: element.accessibilityLabel ?? "", traits: element.accessibilityTraits)
                ]
            }
            if let view = element as? UIView, view.isHidden || view.accessibilityElementsHidden {
                return []
            }
            let elements = (element.accessibilityElements ?? []).compactMap { $0 as? NSObject }
            let children = elements.isEmpty ? (element as? UIView)?.subviews ?? [] : elements
            return children.flatMap { controls(under: $0) }
        }

        /// Does what VoiceOver does when it starts. SwiftUI builds no elements until then.
        private static func setAssistiveTechnologyIsRunning(_ isRunning: Bool) throws {
            typealias Set = @convention(c) (Int32) -> Void
            let library = try #require(dlopen("/usr/lib/libAccessibility.dylib", RTLD_NOW))
            let symbol = try #require(dlsym(library, "_AXSApplicationAccessibilitySetEnabled"))
            unsafeBitCast(symbol, to: Set.self)(isRunning ? 1 : 0)
        }
    }
#endif
