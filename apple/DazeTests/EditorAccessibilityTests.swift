#if os(macOS)
    import AppKit
    import DazeFFI
    import SwiftUI
    import Testing

    @testable import Daze

    @Observable private final class Question {
        var isAsked = true
        var answers = 0
    }

    private struct Asking: View {
        @Bindable var question: Question
        var body: some View {
            Color.clear
                .question("Sure?", isPresented: $question.isAsked) {
                    CommandButton("OK") { question.answers += 1 }
                }
                .floatingHost()
        }
    }

    /// Reads the editor the way VoiceOver does, so a restyle can't leave a field without a name.
    @MainActor @Suite(.serialized) struct EditorAccessibilityTests {
        private struct Control: CustomStringConvertible {
            let role: NSAccessibility.Role
            let name: String
            var description: String { "\(role.rawValue) “\(name)”" }
        }

        /// AppKit has no constant for a date field's role.
        private static let dateField = NSAccessibility.Role(rawValue: "AXDateTimeArea")

        @Test func everyFieldOfATimedEventHasAName() async {
            let controls = await controls {
                $0.repeat = .rule(
                    rule: RepeatRuleView(
                        frequency: .weekly, interval: 2, weekdays: [.tuesday],
                        monthly: .dayOfMonth, end: .count(occurrences: 12)))
                $0.alerts = [.before(minutes: 15)]
                $0.notes = "Opens the fields under More"
            }
            expectNames(
                [
                    "Title", "Enlarge", "Date", "All day", "Starts", "Ends", "Work", "Weekly",
                    "Interval", "Frequency", "Tuesday", "End", "Number of events", "Alert",
                    "Remove alert", "Add alert", "Notes", "Add location", "More fields",
                ], in: controls)
        }

        @Test func everyFieldOfAnAllDayEventHasAName() async {
            let day = LocalDate(year: 2027, month: 1, day: 26)
            let controls = await controls {
                $0.time = .allDay(start: day, end: LocalDate(year: 2027, month: 1, day: 27))
                $0.repeat = .rule(
                    rule: RepeatRuleView(
                        frequency: .monthly, interval: 2, weekdays: [],
                        monthly: .dayOfMonth,
                        end: .until(date: LocalDate(year: 2027, month: 12, day: 26))))
                $0.alerts = [.onDay(daysBefore: 3, minuteOfDay: 540)]
            }
            expectNames(
                ["Title", "Starts", "Ends", "On", "Last date", "Alert day", "Alert time"],
                in: controls)
        }

        @Test func everyFieldOfAGoogleEventHasAName() async throws {
            let bench = await GoogleBench()
            let engine = bench.engine
            let (id, key) = ("g-critique", "2027-01-13")
            let form = EventForm(
                draft: try engine.draftForEditing(eventId: id, key: key),
                existing: .init(
                    detail: try engine.eventDetail(eventId: id, key: key),
                    more: try engine.eventMore(eventId: id, key: key)),
                isRecurring: true, calendars: bench.model.calendars, context: .test())
            form.attachments.newLink = "example.com"
            expectNames(
                [
                    "Location", "Add guest", "Options for Jordan Lee", "Options for Morgan Diaz",
                    "Options for Studio 2", "Email guests", "Google Meet", "Critique notes",
                    "Remove Critique notes", "Link to a file", "Attachment name", "Add attachment",
                ], in: await controls(of: form, in: bench.model))
        }

        @Test(arguments: [
            (EventTypeView.focusTime, ["Invitations", "Message", "Do not disturb in Google Chat"]),
            (.outOfOffice, ["Invitations", "Message"]),
            (.workingLocation, ["Working from", "Name"]),
        ])
        func everyFieldOfAKindOfEventHasAName(kind: EventTypeView, fields: [String]) async {
            let bench = await GoogleBench()
            let form = EventForm(
                draft: EditorRequest.preview { $0.calendarId = "g-alex" }.draft, isRecurring: false,
                calendars: bench.model.calendars, context: .test())
            form.kind = kind
            form.kindSettings.decline = .newConflicts
            form.kindSettings.place = .office
            expectNames(Set(fields + ["Kind"]), in: await controls(of: form, in: bench.model))
        }

        /// VoiceOver invokes button actions directly without going through `ButtonStyle`, so
        /// dialog dismissal cannot live in the button style.
        @Test func pressingAButtonInAQuestionClosesIt() async throws {
            Self.setAssistiveTechnologyIsRunning(true)
            defer { Self.setAssistiveTechnologyIsRunning(false) }
            let question = Question()
            let host = NSHostingView(rootView: Asking(question: question))
            let window = Self.window(around: host)
            defer { window.close() }
            var button: NSObject?
            for _ in 0..<100 where button == nil {
                host.layoutSubtreeIfNeeded()
                try await Task.sleep(for: .milliseconds(20))
                button = Self.button("OK", under: host)
            }
            _ = try #require(button).perform(NSSelectorFromString("accessibilityPerformPress"))
            #expect(question.answers == 1)
            #expect(!question.isAsked)
        }

        private static func button(_ title: String, under element: Any) -> NSObject? {
            let role: String? = value("accessibilityRole", of: element)
            if role == NSAccessibility.Role.button.rawValue, name(of: element) == title {
                return element as? NSObject
            }
            let children: [Any] = value("accessibilityChildren", of: element) ?? []
            return children.lazy.compactMap { button(title, under: $0) }.first
        }

        /// Never ordered in, so nothing appears on screen.
        private static func window(around host: NSView) -> NSWindow {
            let window = NSWindow(
                contentRect: CGRect(x: 0, y: 0, width: 480, height: 800), styleMask: .titled,
                backing: .buffered, defer: true)
            window.isReleasedWhenClosed = false
            window.contentView = host
            return window
        }

        private func expectNames(_ names: Set<String>, in controls: [Control]) {
            let unnamed = controls.filter(\.name.isEmpty)
            #expect(unnamed.isEmpty, "Without a name: \(unnamed) among \(controls)")
            let missing = names.subtracting(controls.map(\.name))
            #expect(missing.isEmpty, "Not found: \(missing)")
        }

        /// Everything in the editor that takes input, for a draft changed by `change`.
        private func controls(_ change: (inout EventDraft) -> Void) async -> [Control] {
            let model = await AppModel.started()
            let form = EventForm(
                draft: EditorRequest.preview(change).draft, isRecurring: false,
                calendars: model.calendars, context: model.clock.context)
            return await controls(of: form, in: model)
        }

        private func controls(of form: EventForm, in model: AppModel) async -> [Control] {
            Self.setAssistiveTechnologyIsRunning(true)
            defer { Self.setAssistiveTechnologyIsRunning(false) }
            let host = NSHostingView(rootView: EventEditorForm(form: form).environment(model))
            let window = Self.window(around: host)
            defer { window.close() }
            var found: [Control] = []
            // The tree fills in over a few updates. Take it once it stops growing.
            for _ in 0..<100 {
                host.layoutSubtreeIfNeeded()
                try? await Task.sleep(for: .milliseconds(20))
                let next = Self.controls(under: host)
                if !next.isEmpty, next.count == found.count { return next }
                found = next
            }
            return found
        }

        private static func controls(under element: Any) -> [Control] {
            let role = NSAccessibility.Role(rawValue: value("accessibilityRole", of: element) ?? "")
            let inputs: Set<NSAccessibility.Role> = [
                .textField, .textArea, dateField, .popUpButton, .menuButton, .checkBox,
                .incrementor, .button, .link,
            ]
            var found: [Control] = []
            if inputs.contains(role) {
                found.append(Control(role: role, name: name(of: element)))
            }
            // The arrows inside a stepper or date field are the system's, which reads them as
            // part of the field.
            if role == .incrementor || role == dateField || role == .scrollBar { return found }
            let children: [Any] = value("accessibilityChildren", of: element) ?? []
            return children.reduce(into: found) { $0 += controls(under: $1) }
        }

        /// Its label or, as menus have, its title. Titles can be attributed strings.
        private static func name(of element: Any) -> String {
            for key in ["accessibilityLabel", "accessibilityTitle"] {
                let words: Any? = value(key, of: element)
                let name = (words as? NSAttributedString)?.string ?? words as? String ?? ""
                if !name.isEmpty { return name }
            }
            return ""
        }

        /// Does what VoiceOver does when it starts. SwiftUI builds no elements until then.
        private static func setAssistiveTechnologyIsRunning(_ isRunning: Bool) {
            NSApp.perform(
                NSSelectorFromString("accessibilitySetValue:forAttribute:"), with: isRunning as NSNumber,
                with: "AXEnhancedUserInterface")
        }

        /// SwiftUI's elements answer the accessibility methods without declaring the protocol.
        private static func value<Value>(_ key: String, of element: Any) -> Value? {
            guard let object = element as? NSObject, object.responds(to: NSSelectorFromString(key)) else {
                return nil
            }
            return object.value(forKey: key) as? Value
        }
    }
#endif
