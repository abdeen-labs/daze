import DazeFFI
import SwiftUI

/// Editable row representing a single alert rule condition.
struct ConditionRowView: View {
    let row: RuleEditorModel.ConditionRow
    let model: RuleEditorModel

    var body: some View {
        HStack(spacing: 6) {
            WrappingLine {
                controls
            }
            Spacer(minLength: 0)
            Button("Remove condition", icon: .close) {
                model.removeCondition(row.id)
            }
            .buttonStyle(.dazeSmallIcon)
            .help("Remove this condition")
        }
        .accessibilityElement(children: .contain)
    }

    @ViewBuilder private var controls: some View {
        switch row.condition {
        case .allDay(let value):
            YesNoCondition("All-day", value, yes: "Is an all-day event", no: "Isn’t an all-day event") {
                set(.allDay(value: $0))
            }
        case .hasLocation(let value):
            YesNoCondition("Location", value, yes: "Has a location", no: "Has no location") {
                set(.hasLocation(value: $0))
            }
        case .hasGuests(let value):
            YesNoCondition("Guests", value, yes: "Has guests", no: "Has no guests") {
                set(.hasGuests(value: $0))
            }
        case .hasVideoLink(let value):
            YesNoCondition("Video link", value, yes: "Has a video link", no: "Has no video link") {
                set(.hasVideoLink(value: $0))
            }
        case .rsvp(let statuses):
            ChoicesCondition(
                label: "Your reply is", choices: RsvpView.choices, chosen: statuses,
                name: \.name
            ) {
                set(.rsvp(statuses: $0))
            }
        case .eventType(let types):
            ChoicesCondition(
                label: "Event type is", choices: EventTypeView.choices, chosen: types,
                name: \.name
            ) {
                set(.eventType(types: $0))
            }
        case .titleContains(let text):
            TitleCondition(
                text: Binding(get: { text }, set: { set(.titleContains(text: $0)) }))
        case .duration(let comparison, let minutes):
            LengthCondition(
                comparison: comparison, minutes: Int(minutes), unit: row.unit,
                setUnit: { model.setLengthUnit($0, of: row.id) }
            ) {
                set(.duration(comparison: $0, minutes: UInt32($1)))
            }
        case .timeOfDay(let from, let to):
            TimeOfDayCondition(from: Int(from), to: Int(to)) {
                set(.timeOfDay(fromMinute: UInt32($0), toMinute: UInt32($1)))
            }
        }
    }

    private func set(_ condition: ConditionView) {
        model.setCondition(condition, of: row.id)
    }
}

private struct YesNoCondition: View {
    let label: LocalizedStringKey
    let value: Bool
    let yes: LocalizedStringResource
    let no: LocalizedStringResource
    let onChange: (Bool) -> Void

    init(
        _ label: LocalizedStringKey, _ value: Bool, yes: LocalizedStringResource,
        no: LocalizedStringResource, onChange: @escaping (Bool) -> Void
    ) {
        self.label = label
        self.value = value
        self.yes = yes
        self.no = no
        self.onChange = onChange
    }

    var body: some View {
        ChoiceMenu(
            label, selection: Binding(get: { value }, set: { onChange($0) }),
            current: Text(value ? yes : no)
        ) {
            Text(yes).tag(true)
            Text(no).tag(false)
        }
    }
}

/// Multi-select pill group where matching any selected option satisfies the condition.
private struct ChoicesCondition<Choice: Hashable>: View {
    let label: LocalizedStringResource
    let choices: [Choice]
    let chosen: [Choice]
    let name: (Choice) -> String
    let onChange: ([Choice]) -> Void

    var body: some View {
        Text(label)
            .accessibilityHidden(true)
        WrappingLine(spacing: Theme.Control.pillSpacing) {
            ForEach(choices, id: \.self) { choice in
                let isChosen = chosen.contains(choice)
                Button(name(choice)) {
                    // Preserve the display order of choices.
                    onChange(choices.filter { $0 == choice ? !isChosen : chosen.contains($0) })
                }
                .buttonStyle(PillStyle(isSelected: isChosen))
                .accessibilityAddTraits(isChosen ? .isSelected : [])
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel(Text(label))
    }
}

private struct TitleCondition: View {
    @Binding var text: String

    var body: some View {
        Text("Title contains").accessibilityHidden(true)
        TextField("Title contains", text: $text, prompt: Text("Text"))
            .labelsHidden()
            .fieldSurface("Title contains")
            .frame(minWidth: 180)
            .fillsLine()
    }
}

private struct LengthCondition: View {
    private static let amounts = 1...999

    let comparison: ComparisonView
    let minutes: Int
    let unit: TimeUnit
    let setUnit: (TimeUnit) -> Void
    let onChange: (ComparisonView, _ minutes: Int) -> Void

    var body: some View {
        let amount = minutes / unit.minutes
        ChoiceMenu(
            "Length",
            selection: Binding(get: { comparison }, set: { onChange($0, minutes) }),
            current: comparison == .atLeast ? Text("Lasts at least") : Text("Lasts at most")
        ) {
            Text("Lasts at least").tag(ComparisonView.atLeast)
            Text("Lasts at most").tag(ComparisonView.atMost)
        }
        AmountField("Amount", amount: amount) { number, isTyping in
            if isTyping, !Self.amounts.contains(number) { return amount }
            return set(number)
        } onStep: { direction in
            _ = set(amount + direction)
        }
        ChoiceMenu(
            "Unit", selection: Binding(get: { unit }, set: { setUnit($0) }),
            current: Text(unit.label(amount: amount))
        ) {
            ForEach(TimeUnit.allCases, id: \.self) { unit in
                Text(unit.label(amount: amount)).tag(unit)
            }
        }
    }

    private func set(_ number: Int) -> Int {
        let amount = min(max(number, Self.amounts.lowerBound), Self.amounts.upperBound)
        onChange(comparison, amount * unit.minutes)
        return amount
    }
}

private struct TimeOfDayCondition: View {
    let from: Int
    let to: Int
    let onChange: (_ from: Int, _ to: Int) -> Void

    var body: some View {
        Text("Starts between")
        TimeOfDayField("Earliest start", minuteOfDay: from) { onChange($0, to) }
        Text("and", comment: "Between two times of day: “Starts between 9:00 AM and 5:00 PM”.")
        // Midnight (0) as an end time represents end of day (1440).
        TimeOfDayField("Latest start", minuteOfDay: to % 1440) {
            onChange(from, $0 == 0 ? 1440 : $0)
        }
    }
}

private extension TimeUnit {
    /// Pluralized unit label matching the preceding numeric field.
    func label(amount: Int) -> LocalizedStringResource {
        switch self {
        case .minutes: amount == 1 ? "minute" : "minutes"
        case .hours: amount == 1 ? "hour" : "hours"
        case .days: amount == 1 ? "day" : "days"
        case .weeks: amount == 1 ? "week" : "weeks"
        }
    }
}
