import DazeFFI
import SwiftUI

#if os(macOS)
    /// Recurrence editor controls: preset pills, custom frequency/weekday builder, and end condition.
    struct RepeatFields<Form: RepeatEditing>: View {
        @Bindable var form: Form

        var body: some View {
            EditorSection("Repeats") {
                ChoicePills(
                    label: "Repeats", selection: $form.repeatOption,
                    choices: form.repeatOptions.map { .init(value: $0, title: $0.title) })
                if form.repeatChoice == .keep, let text = form.keptRule {
                    Text(text)
                        .fixedSize(horizontal: false, vertical: true)
                        .textSelection(.enabled)
                }
                if form.repeatChoice == .custom { CustomRuleFields(form: form) }
                if form.rule != nil { RepeatEndField(form: form) }
                if form.repeatChoice == .custom { RuleSummary(form: form) }
                if let problem = form.repeatProblem { ProblemText(problem) }
            }
            .onAppear {
                // Expand non-pill preset rules into the custom rule editor.
                if case .preset = form.repeatChoice, form.repeatOption == .custom {
                    form.repeatChoice = .custom
                }
            }
        }
    }
#else
    /// Repeat rule on one line, with a page for a custom one.
    struct RepeatRow<Form: RepeatEditing>: View {
        @State private var edit: CustomEdit<RepeatState>?

        @Bindable var form: Form

        var body: some View {
            VStack(alignment: .leading, spacing: Theme.Space.s) {
                ChoiceMenu("Repeat", selection: option, current: Text(current), isRow: true) {
                    ForEach(form.repeatOptions, id: \.self) { option in
                        Text(option == .custom ? String(localized: "Custom…") : option.title)
                            .tag(option)
                    }
                }
                if let problem = form.repeatProblem { ProblemText(problem) }
            }
            .customPage(
                "Custom repeat", editing: $form.repeats, edit: $edit, problem: form.repeatProblem
            ) {
                CustomRuleFields(form: form)
                RepeatEndField(form: form)
                RuleSummary(form: form)
            }
        }

        /// A preset with an end counts as custom, because only the custom page shows the end.
        private var option: Binding<RepeatOption> {
            Binding {
                form.repeatEnd == .never || form.rule == nil ? form.repeatOption : .custom
            } set: { option in
                guard option == .custom else {
                    form.repeatOption = option
                    form.repeatEnd = .never
                    return
                }
                let saved = form.repeats
                form.repeatOption = .custom
                edit = CustomEdit(saved: saved, opened: form.repeats)
            }
        }

        private var current: String {
            let option = option.wrappedValue
            if option == .keep, let text = form.keptRule { return text }
            guard option == .custom, let rule = form.rule else { return option.title }
            return rule.summary(start: form.startDay, in: form.context)
        }
    }
#endif

/// Recurrence choices offered by name.
private enum RepeatOption: Hashable {
    case keep, never, daily, weekly, monthly, custom

    var title: String {
        switch self {
        case .keep:
            String(localized: "Current", comment: "Keep the event’s existing custom recurrence rule unchanged.")
        case .never: String(localized: "Never")
        case .daily: String(localized: "Daily")
        case .weekly: String(localized: "Weekly")
        case .monthly: String(localized: "Monthly")
        case .custom: String(localized: "Custom")
        }
    }
}

extension RepeatEditing {
    fileprivate var repeatOptions: [RepeatOption] {
        (keptRule == nil ? [] : [.keep]) + [.never, .daily, .weekly, .monthly, .custom]
    }

    fileprivate var repeatOption: RepeatOption {
        get {
            switch repeatChoice {
            case .never: .never
            case .keep: .keep
            case .preset(.daily): .daily
            case .preset(.weekly): .weekly
            case .preset(.monthlyOnDay): .monthly
            case .preset, .custom: .custom
            }
        }
        set {
            switch newValue {
            case .never: repeatChoice = .never
            case .keep: repeatChoice = .keep
            case .daily: repeatChoice = .preset(.daily)
            case .weekly: repeatChoice = .preset(.weekly)
            case .monthly: repeatChoice = .preset(.monthlyOnDay)
            case .custom: repeatChoice = .custom
            }
        }
    }
}

/// The chosen rule as a sentence.
private struct RuleSummary<Form: RepeatEditing>: View {
    let form: Form

    var body: some View {
        if let rule = form.rule {
            FormNote(Text(rule.summary(start: form.startDay, in: form.context)))
        }
    }
}

private struct CustomRuleFields<Form: RepeatEditing>: View {
    @Bindable var form: Form

    var body: some View {
        let symbols = form.context.calendar.veryShortStandaloneWeekdaySymbols
        WrappingLine(spacing: Theme.Space.s) {
            Text("Every", comment: "Starts a repeat rule: “Every 2 weeks”.")
            NumberField("Interval", value: $form.interval, in: 1...999)
            ChoiceMenu("Frequency", selection: $form.frequency, current: name(form.frequency)) {
                ForEach(
                    [FrequencyView.daily, .weekly, .monthly, .yearly], id: \.self
                ) { frequency in
                    name(frequency).tag(frequency)
                }
            }
            if form.frequency == .monthly {
                ChoiceMenu(
                    "On", selection: $form.monthlyMode,
                    current: Text(form.monthlyMode.description(start: form.startDay, in: form.context))
                ) {
                    ForEach([MonthlyModeView.dayOfMonth, .weekdayOfMonth], id: \.self) { mode in
                        Text(mode.description(start: form.startDay, in: form.context)).tag(mode)
                    }
                }
            }
        }
        if form.frequency == .weekly {
            WrappingLine(spacing: Theme.Space.xs) {
                ForEach(WeekdayView.ordered(in: form.context), id: \.self) { weekday in
                    let isOn = form.repeats(on: weekday)
                    Button {
                        form.setRepeats(!isOn, on: weekday)
                    } label: {
                        Text(symbols[weekday.index]).frame(minWidth: 12)
                    }
                    .buttonStyle(PillStyle(isSelected: isOn))
                    .accessibilityLabel(weekday.name(in: form.context))
                    .accessibilityAddTraits(isOn ? [.isToggle, .isSelected] : .isToggle)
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

private enum RepeatEndKind: Hashable {
    case never, date, count

    var name: LocalizedStringKey {
        switch self {
        case .never: "forever"
        case .date: "until"
        case .count: "for"
        }
    }
}

private struct RepeatEndField<Form: RepeatEditing>: View {
    @Environment(AppModel.self) private var model

    @Bindable var form: Form

    var body: some View {
        WrappingLine(spacing: Theme.Space.s) {
            ChoiceMenu("End", selection: kind, current: Text(kind.wrappedValue.name)) {
                ForEach([RepeatEndKind.never, .date, .count], id: \.self) { Text($0.name).tag($0) }
            }
            switch form.repeatEnd {
            case .never: EmptyView()
            case .until(let date):
                DateButton(
                    label: "Last date",
                    day: Binding { Day(date) } set: { form.repeatEnd = .until(date: $0.localDate) },
                    context: form.context, today: model.clock.today, isShort: true)
            case .count(let count):
                NumberField(
                    "Number of events",
                    value: Binding {
                        Int(count)
                    } set: {
                        form.repeatEnd = .count(occurrences: UInt32($0))
                    }, in: 1...999)
                Text(form.countName(Int(count)))
            }
        }
    }

    private var kind: Binding<RepeatEndKind> {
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

/// Compact numeric stepper with inline text entry clamped to `range`.
struct NumberField: View {
    @ScaledMetric private var width: CGFloat = 34

    let label: LocalizedStringKey
    @Binding var value: Int
    let range: ClosedRange<Int>

    init(_ label: LocalizedStringKey, value: Binding<Int>, in range: ClosedRange<Int>) {
        self.label = label
        _value = value
        self.range = range
    }

    var body: some View {
        HStack(spacing: 0) {
            Button("Decrease", icon: .minus) { limited.wrappedValue -= 1 }
                .disabled(value <= range.lowerBound)
            TextField(label, value: limited, format: .number)
                .labelsHidden()
                .textFieldStyle(.plain)
                .font(Theme.Typeface.strong)
                .monospacedDigit()
                .multilineTextAlignment(.center)
                .numberEntry()
                .frame(width: width)
            Button("Increase", icon: .plus) { limited.wrappedValue += 1 }
                .disabled(value >= range.upperBound)
        }
        .buttonStyle(DazeButtonStyle(kind: .quiet, size: .small, isIcon: true))
        .padding(.horizontal, 3)
        .frame(minHeight: Theme.Control.height)
        .background(.dazeLane, in: Pill())
        .typingArea()
        .accessibilityRepresentation {
            Stepper(label, value: limited, in: range).accessibilityValue(Text(value, format: .number))
        }
    }

    private var limited: Binding<Int> {
        Binding { value } set: { value = min(max($0, range.lowerBound), range.upperBound) }
    }
}
