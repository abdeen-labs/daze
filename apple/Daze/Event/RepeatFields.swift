import DazeFFI
import SwiftUI

/// How the event repeats: the common rules as pills, the pieces of a custom one, and when it ends.
struct RepeatFields: View {
    private enum Choice: Hashable {
        case never, keep, daily, weekly, monthly, custom
    }

    @Bindable var form: EventForm

    var body: some View {
        EditorSection("Repeats") {
            ChoicePills(label: "Repeats", selection: choice, choices: choices)
            if form.repeatChoice == .keep, let text = form.keptRule {
                Text(text)
                    .fixedSize(horizontal: false, vertical: true)
                    .textSelection(.enabled)
            }
            if form.repeatChoice == .custom { CustomRuleFields(form: form) }
            if form.rule != nil { RepeatEndField(form: form) }
            if form.repeatChoice == .custom, let rule = form.rule {
                Text(rule.summary(start: form.startDay, in: form.context))
                    .font(Theme.Typeface.note)
                    .foregroundStyle(.dazeMuted)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if let problem = form.problem(in: .repeats) { ProblemText(problem) }
        }
        .onAppear {
            // Rules without a pill are shown by their pieces.
            if case .preset = form.repeatChoice, choice.wrappedValue == .custom {
                form.repeatChoice = .custom
            }
        }
    }

    private var choice: Binding<Choice> {
        Binding {
            switch form.repeatChoice {
            case .never: .never
            case .keep: .keep
            case .preset(.daily): .daily
            case .preset(.weekly): .weekly
            case .preset(.monthlyOnDay): .monthly
            case .preset, .custom: .custom
            }
        } set: { choice in
            switch choice {
            case .never: form.repeatChoice = .never
            case .keep: form.repeatChoice = .keep
            case .daily: form.repeatChoice = .preset(.daily)
            case .weekly: form.repeatChoice = .preset(.weekly)
            case .monthly: form.repeatChoice = .preset(.monthlyOnDay)
            case .custom: form.repeatChoice = .custom
            }
        }
    }

    private var choices: [ChoicePills<Choice>.Choice] {
        var choices: [ChoicePills<Choice>.Choice] = [
            .init(value: .never, title: String(localized: "Never")),
            .init(value: .daily, title: String(localized: "Daily")),
            .init(value: .weekly, title: String(localized: "Weekly")),
            .init(value: .monthly, title: String(localized: "Monthly")),
            .init(value: .custom, title: String(localized: "Custom")),
        ]
        if form.keptRule != nil {
            choices.insert(.init(value: .keep, title: String(localized: "As it is", comment: "Keeps the event's own repeat rule, which the editor can't show.")), at: 0)
        }
        return choices
    }
}

private struct CustomRuleFields: View {
    @Bindable var form: EventForm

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

private struct RepeatEndField: View {
    @Environment(AppModel.self) private var model

    private enum Kind: Hashable {
        case never, date, count

        var name: LocalizedStringKey {
            switch self {
            case .never: "with no end"
            case .date: "until"
            case .count: "for"
            }
        }
    }

    @Bindable var form: EventForm

    var body: some View {
        WrappingLine(spacing: Theme.Space.s) {
            ChoiceMenu("End", selection: kind, current: Text(kind.wrappedValue.name)) {
                ForEach([Kind.never, .date, .count], id: \.self) { Text($0.name).tag($0) }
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
                Text(count == 1 ? "event" : "events")
            }
        }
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

/// A small number between buttons that change it. What is typed is kept within `range`.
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
            Button("Less", icon: .minus) { limited.wrappedValue -= 1 }
                .disabled(value <= range.lowerBound)
            TextField(label, value: limited, format: .number)
                .labelsHidden()
                .textFieldStyle(.plain)
                .font(Theme.Typeface.strong)
                .monospacedDigit()
                .multilineTextAlignment(.center)
                .numberEntry()
                .frame(width: width)
            Button("More", icon: .plus) { limited.wrappedValue += 1 }
                .disabled(value >= range.upperBound)
        }
        .buttonStyle(DazeButtonStyle(kind: .quiet, size: .small, isIcon: true))
        .padding(.horizontal, 3)
        .frame(minHeight: Theme.Control.height)
        .background(.dazeLane, in: Pill())
        .accessibilityRepresentation {
            Stepper(label, value: limited, in: range).accessibilityValue(Text(value, format: .number))
        }
    }

    private var limited: Binding<Int> {
        Binding { value } set: { value = min(max($0, range.lowerBound), range.upperBound) }
    }
}
