import DazeFFI
import SwiftUI

/// How the event repeats: a menu of common rules, the pieces of a custom one, and when
/// it ends.
struct RepeatFields: View {
    @Bindable var form: EventForm

    var body: some View {
        EditorChoiceRow(
            "Repeat", systemImage: "repeat", selection: $form.repeatChoice, current: current
        ) {
            Text("Never").tag(EventForm.RepeatChoice.never)
            if form.keptRule != nil {
                Text("Current Custom Rule").tag(EventForm.RepeatChoice.keep)
            }
            Divider()
            ForEach(RepeatPreset.allCases, id: \.self) { preset in
                Text(preset.label(start: form.startDay, in: form.context))
                    .tag(EventForm.RepeatChoice.preset(preset))
            }
            Divider()
            Text("Custom…").tag(EventForm.RepeatChoice.custom)
        }
        if form.repeatChoice == .keep, let text = form.keptRule {
            KeptRule(text: text) { form.repeatChoice = .custom }
        }
        if form.repeatChoice == .custom { CustomRuleFields(form: form) }
        if let rule = form.rule {
            RepeatEndField(form: form)
            if form.repeatChoice == .custom || rule.end != .never {
                EditorNote {
                    Text(rule.summary(start: form.startDay, in: form.context))
                        .font(Theme.Typeface.note)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
        }
        if let problem = form.problem(in: .repeats) { EditorNote { ProblemText(problem) } }
    }

    private var current: Text {
        switch form.repeatChoice {
        case .never: Text("Never")
        case .keep: Text("Current Custom Rule")
        case .preset(let preset): Text(preset.label(start: form.startDay, in: form.context))
        case .custom: Text("Custom…")
        }
    }
}

private struct KeptRule: View {
    let text: String
    let replace: () -> Void

    var body: some View {
        EditorNote {
            VStack(alignment: .leading, spacing: Theme.Space.s) {
                Text(text)
                    .fixedSize(horizontal: false, vertical: true)
                    .textSelection(.enabled)
                Text("Daze keeps this rule as it is unless you replace it.")
                    .font(Theme.Typeface.note)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                Button("Replace…", action: replace)
                    .formButtonStyle()
            }
        }
    }
}

private struct CustomRuleFields: View {
    @Bindable var form: EventForm

    /// A line on iPhone has no room for more than a letter each.
    private var symbols: [String] {
        #if os(macOS)
            form.context.calendar.shortStandaloneWeekdaySymbols
        #else
            form.context.calendar.veryShortStandaloneWeekdaySymbols
        #endif
    }

    var body: some View {
        EditorRow("Every") {
            ControlRow {
                NumberField("Interval", value: $form.interval, in: 1...999)
                ChoiceMenu(
                    "Frequency", selection: $form.frequency, current: name(form.frequency)
                ) {
                    ForEach(
                        [FrequencyView.daily, .weekly, .monthly, .yearly], id: \.self
                    ) { frequency in
                        name(frequency).tag(frequency)
                    }
                }
            }
        }
        if form.frequency == .weekly {
            EditorRow("On") {
                ControlRow(spacing: Theme.Space.xs) {
                    ForEach(WeekdayView.ordered(in: form.context), id: \.self) { weekday in
                        Toggle(
                            isOn: Binding {
                                form.repeats(on: weekday)
                            } set: {
                                form.setRepeats($0, on: weekday)
                            }
                        ) {
                            Text(symbols[weekday.index])
                        }
                        #if os(macOS)
                            .toggleStyle(DazeDayToggleStyle())
                        #else
                            .toggleStyle(.button)
                        #endif
                        .accessibilityLabel(weekday.name(in: form.context))
                    }
                }
            }
        }
        if form.frequency == .monthly {
            EditorChoiceRow(
                "On", selection: $form.monthlyMode,
                current: Text(form.monthlyMode.label(start: form.startDay, in: form.context))
            ) {
                ForEach([MonthlyModeView.dayOfMonth, .weekdayOfMonth], id: \.self) { mode in
                    Text(mode.label(start: form.startDay, in: form.context)).tag(mode)
                }
            }
        }
    }

    private func name(_ frequency: FrequencyView) -> Text {
        switch frequency {
        case .daily: Text(form.interval == 1 ? "day" : "days")
        case .weekly: Text(form.interval == 1 ? "week" : "weeks")
        case .monthly: Text(form.interval == 1 ? "month" : "months")
        case .yearly: Text(form.interval == 1 ? "year" : "years")
        }
    }
}

private struct RepeatEndField: View {
    private enum Kind: Hashable {
        case never, date, count

        var name: LocalizedStringKey {
            switch self {
            case .never: "Never"
            case .date: "On Date"
            case .count: "After"
            }
        }
    }

    @Bindable var form: EventForm

    var body: some View {
        #if os(macOS)
            EditorRow("End Repeat") {
                ControlRow {
                    ChoiceMenu("End Repeat", selection: kind, current: current) { choices }
                    switch form.repeatEnd {
                    case .never: EmptyView()
                    case .until(let date): lastDate(date)
                    case .count(let count): number(of: count)
                    }
                }
            }
        #else
            // The menu has a row to itself, so that all of the row opens it.
            EditorChoiceRow("End Repeat", selection: kind, current: current) { choices }
            switch form.repeatEnd {
            case .never: EmptyView()
            case .until(let date): EditorRow("Last Date") { lastDate(date) }
            case .count(let count): EditorRow("Number") { ControlRow { number(of: count) } }
            }
        #endif
    }

    private var current: Text { Text(kind.wrappedValue.name) }

    private var choices: some View {
        ForEach([Kind.never, .date, .count], id: \.self) { Text($0.name).tag($0) }
    }

    private func lastDate(_ date: LocalDate) -> some View {
        DatePicker(
            "Last Date",
            selection: Binding {
                Day(date).gmtDate
            } set: {
                var day = Day(date)
                day.gmtDate = $0
                form.repeatEnd = .until(date: day.localDate)
            }, displayedComponents: .date
        )
        .labelsHidden()
    }

    @ViewBuilder private func number(of count: UInt32) -> some View {
        NumberField(
            "Number of Events",
            value: Binding {
                Int(count)
            } set: {
                form.repeatEnd = .count(occurrences: UInt32($0))
            }, in: 1...999)
        Text(count == 1 ? "event" : "events")
    }

    private var kind: Binding<Kind> {
        Binding {
            switch form.repeatEnd {
            case .never: .never
            case .until: .date
            case .count: .count
            }
        } set: { kind in
            switch kind {
            case .never: form.repeatEnd = .never
            case .date: form.repeatEnd = .until(date: form.suggestedLastDay.localDate)
            case .count: form.repeatEnd = .count(occurrences: 10)
            }
        }
    }
}

/// A small number with a stepper. What is typed is kept within `range`.
struct NumberField: View {
    @ScaledMetric private var width: CGFloat = 48

    let label: LocalizedStringKey
    @Binding var value: Int
    let range: ClosedRange<Int>

    init(_ label: LocalizedStringKey, value: Binding<Int>, in range: ClosedRange<Int>) {
        self.label = label
        _value = value
        self.range = range
    }

    var body: some View {
        HStack(spacing: 2) {
            TextField(label, value: limited, format: .number)
                .labelsHidden()
                .multilineTextAlignment(.trailing)
                .numberEntry()
                #if os(macOS)
                    .fieldSurface(label)
                #else
                    .textFieldStyle(.roundedBorder)
                    .accessibilityLabel(label)
                #endif
                .frame(width: width)
            Stepper(label, value: limited, in: range)
                .labelsHidden()
                .fixedSize()
        }
    }

    private var limited: Binding<Int> {
        Binding { value } set: { value = min(max($0, range.lowerBound), range.upperBound) }
    }
}
