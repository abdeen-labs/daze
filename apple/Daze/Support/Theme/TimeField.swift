import SwiftUI

/// Parses flexible time-of-day input such as "9", "930", "9:30 pm", or "21.15".
nonisolated enum TimeText {
    /// Returns minutes after midnight, or nil if unparseable. In 12-hour locales without an AM/PM
    /// suffix, ambiguous hours resolve to whichever of AM or PM is nearest `current`.
    static func minute(from text: String, near current: Int, in context: DateContext) -> Int? {
        let text = text.lowercased(with: context.calendar.locale)
        let digits = text.filter(\.isNumber).compactMap(\.wholeNumberValue)
        guard (1...4).contains(digits.count) else { return nil }
        let parts = text.split { !$0.isNumber }.map(String.init)
        var hour: Int
        let minute: Int
        if parts.count >= 2 {
            guard let first = number(parts[0]), let second = number(parts[1]), parts.count == 2
            else { return nil }
            (hour, minute) = (first, second)
        } else {
            let value = digits.reduce(0) { $0 * 10 + $1 }
            (hour, minute) = digits.count <= 2 ? (value, 0) : (value / 100, value % 100)
        }
        guard (0...24).contains(hour), (0..<60).contains(minute) else { return nil }
        if hour == 24 { return minute == 0 ? 0 : nil }

        let calendar = context.calendar
        let letters = text.filter(\.isLetter)
        let isMorning = !letters.isEmpty && matches(letters, calendar.amSymbol, "am")
        let isEvening = !letters.isEmpty && matches(letters, calendar.pmSymbol, "pm")
        if isMorning || isEvening {
            guard (1...12).contains(hour) else { return hour * 60 + minute }
            return (hour % 12 + (isEvening ? 12 : 0)) * 60 + minute
        }
        if !uses24Hours(context), (1...12).contains(hour) {
            let early = (hour % 12) * 60 + minute
            let late = early + 720
            hour = abs(late - current) < abs(early - current) ? late / 60 : early / 60
        }
        return hour * 60 + minute
    }

    private static func number(_ text: String) -> Int? {
        let digits = text.compactMap(\.wholeNumberValue)
        return digits.isEmpty ? nil : digits.reduce(0) { $0 * 10 + $1 }
    }

    /// Matches single-letter or prefix abbreviations (e.g., "9p").
    private static func matches(_ letters: String, _ symbol: String, _ short: String) -> Bool {
        let symbol = symbol.lowercased().filter(\.isLetter)
        return !symbol.isEmpty && symbol.hasPrefix(letters) || short.hasPrefix(letters)
    }

    private static func uses24Hours(_ context: DateContext) -> Bool {
        let cycle = context.calendar.locale?.hourCycle
        return cycle == .zeroToTwentyThree || cycle == .oneToTwentyFour
    }
}

/// Inline editable time-of-day field; Up/Down arrow keys adjust by 5 minutes.
struct TimeField: View {
    @FocusState private var isFocused: Bool
    @State private var text = ""

    let label: LocalizedStringKey
    let minute: Int
    let context: DateContext
    var isInvalid = false
    let change: (Int) -> Void

    var body: some View {
        // Hidden text sizes the field to its displayed value so time ranges stay compact.
        Text(verbatim: isFocused ? text + "  " : shown)
            .opacity(0)
            .accessibilityHidden(true)
            .overlay(alignment: .leading) {
                TextField(label, text: $text, prompt: Text(verbatim: shown))
                    .textFieldStyle(.plain)
                    .labelsHidden()
                    .focused($isFocused)
                    .numberEntry()
                    .onSubmit(take)
                    .accessibilityLabel(label)
            }
        .monospacedDigit()
        .foregroundStyle(isInvalid ? .dazeDanger : .dazeInk)
        .fixedSize()
        .background(alignment: .bottom) {
            if isFocused { Pill().fill(.dazeAccent).frame(height: 2).offset(y: 3) }
        }
        .onAppear { text = shown }
        .onChange(of: minute) { text = shown }
        .onChange(of: isFocused) { if !isFocused { take() } }
        .onKeyPress(keys: [.upArrow, .downArrow]) { press in
            let step = press.key == .upArrow ? 5 : -5
            change((minute + step + 1440) % 1440)
            return .handled
        }
    }

    private var shown: String { context.timeOfDay(minute: minute) }

    private func take() {
        if text != shown, let typed = TimeText.minute(from: text, near: minute, in: context) {
            change(typed)
        }
        text = shown
    }
}

/// Pill-styled `TimeField` matching surrounding form controls.
struct TimeButton: View {
    let label: LocalizedStringKey
    let minute: Int
    let context: DateContext
    let change: (Int) -> Void

    var body: some View {
        TimeField(label: label, minute: minute, context: context, change: change)
            .font(Theme.Typeface.strong)
            .padding(.horizontal, 14)
            .frame(minHeight: Theme.Control.height)
            .background(.dazeLane, in: Pill())
    }
}
