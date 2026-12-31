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
        let hour: Int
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
        if !context.uses24Hours, (1...12).contains(hour) {
            return nearest(hour: hour, minute: minute, to: current)
        }
        return hour * 60 + minute
    }

    /// Resolves a 12-hour time without an AM/PM indicator to whichever half-day is nearest
    /// `current`.
    static func nearest(hour: Int, minute: Int, to current: Int) -> Int {
        let early = (hour % 12) * 60 + minute
        let late = early + 720
        return abs(late - current) < abs(early - current) ? late : early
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
}

nonisolated extension DateContext {
    var uses24Hours: Bool {
        let cycle = calendar.locale?.hourCycle
        return cycle == .zeroToTwentyThree || cycle == .oneToTwentyFour
    }
}

/// Inline editable time-of-day field: text field on macOS, custom number pad on iOS.
/// Up/Down arrow keys adjust by 5 minutes.
struct TimeField: View {
    #if os(macOS)
        @FocusState private var isFocused: Bool
        @State private var text = ""
    #else
        @State private var isFocused = false
        /// Active digit entry while editing; committed on completion or pad dismissal.
        @State private var entry: TimeEntry?
        @State private var ownSession = TimePadSession()
    #endif

    let label: LocalizedStringKey
    let minute: Int
    let context: DateContext
    var isInvalid = false
    /// Optional external session allowing another field to focus this time pad.
    var session: TimePadSession?
    /// Next field session focused when tapping the pad's Next button.
    var next: TimePadSession?
    let change: (Int) -> Void

    private var shown: String { context.timeOfDay(minute: minute) }

    #if os(macOS)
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

        private func take() {
            if text != shown, let typed = TimeText.minute(from: text, near: minute, in: context) {
                change(typed)
            }
            text = shown
        }
    #else
        var body: some View {
            let session = session ?? ownSession
            ZStack(alignment: .leading) {
                // Preserve field width while fewer digits are entered.
                Text(verbatim: shown).opacity(0)
                Text(verbatim: entry?.text(in: context) ?? shown)
                    .foregroundStyle(isInvalid ? .dazeDanger : .dazeInk)
                    .opacity(entry?.digits.isEmpty == true ? 0.3 : 1)
            }
            .monospacedDigit()
            .fixedSize()
            .background {
                // Highlight the current time to indicate that the first digit replaces it.
                if isFocused, entry == nil {
                    RoundedRectangle(cornerRadius: 6).fill(.dazeAccent.opacity(0.28))
                        .padding(.horizontal, -4)
                }
            }
            .background(alignment: .bottom) {
                if isFocused { Pill().fill(.dazeAccent).frame(height: 2).offset(y: 3) }
            }
            .overlay {
                TimePadHost(
                    pad: TimePad(
                        label: label, context: context,
                        digits: Set((0...9).filter((entry ?? newEntry).canTake)),
                        isEvening: context.uses24Hours ? nil : (entry?.minute ?? minute) >= 720,
                        hasNext: next != nil, press: press),
                    session: session
                ) { isFocused in
                    if !isFocused { take() }
                    self.isFocused = isFocused
                }
                // Expand touch target around the compact time label.
                .padding(-10)
            }
            .onChange(of: minute) { entry = nil }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(label)
            .accessibilityValue(Text(verbatim: entry?.text(in: context) ?? shown))
            .accessibilityAddTraits(.isButton)
            .accessibilityAction { session.begin() }
            .accessibilityAdjustableAction { direction in
                switch direction {
                case .increment: press(.step(5))
                case .decrement: press(.step(-5))
                @unknown default: break
                }
            }
        }

        private var newEntry: TimeEntry { TimeEntry(replacing: minute, in: context) }

        private func press(_ key: TimeKey) {
            switch key {
            case .digit(let digit):
                var entry = entry ?? newEntry
                entry.take(digit)
                self.entry = entry
                if entry.isComplete { set(entry.minute) }
            case .minutes(let minutes): set((entry?.minute ?? minute) / 60 * 60 + minutes)
            case .evening(let isEvening):
                guard !context.uses24Hours else { return }
                if entry?.digits.isEmpty == false {
                    entry?.isEvening = isEvening
                } else {
                    set(minute % 720 + (isEvening ? 720 : 0))
                }
            case .delete:
                var entry = entry ?? TimeEntry(editing: minute, in: context)
                entry.deleteLast()
                self.entry = entry
            case .step(let step): set(((entry?.minute ?? minute) + step + 1440) % 1440)
            case .finish:
                take()
                if let next { next.begin() } else { (session ?? ownSession).end() }
            }
        }

        private func take() {
            if let entry { set(entry.minute) }
        }

        private func set(_ minute: Int) {
            entry = nil
            if minute != self.minute { change(minute) }
        }
    #endif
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
