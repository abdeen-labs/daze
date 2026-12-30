import SwiftUI

/// A number to type over, between buttons that change it one step.
///
/// Valid numbers are forwarded while typing so subsequent actions see them immediately.
/// On blur or submit, the field syncs to the retained value.
struct AmountField: View {
    @Environment(\.locale) private var locale
    @ScaledMetric private var width: CGFloat = 38
    @State private var text: String
    @FocusState private var isFocused: Bool

    let label: LocalizedStringKey
    let amount: Int
    /// Receives the entered number and whether editing is in progress; returns the retained value.
    let onChange: (Int, _ isTyping: Bool) -> Int
    let onStep: (_ direction: Int) -> Void

    init(
        _ label: LocalizedStringKey, amount: Int,
        onChange: @escaping (Int, _ isTyping: Bool) -> Int,
        onStep: @escaping (_ direction: Int) -> Void
    ) {
        self.label = label
        self.amount = amount
        self.onChange = onChange
        self.onStep = onStep
        text = amount.formatted(.number.grouping(.never))
    }

    var body: some View {
        HStack(spacing: 0) {
            Button("Less", icon: .minus) { onStep(-1) }
                .accessibilityHidden(true)
            TextField(label, text: $text)
                .labelsHidden()
                .textFieldStyle(.plain)
                .font(Theme.Typeface.strong)
                .foregroundStyle(.dazeInk)
                .multilineTextAlignment(.center)
                .monospacedDigit()
                .frame(width: width)
                .numberEntry()
                .focused($isFocused)
                .onSubmit(finish)
                .onChange(of: isFocused) { if !isFocused { finish() } }
                .onChange(of: text) {
                    if isFocused, let number { _ = onChange(number, true) }
                }
                .onChange(of: amount) { if !isFocused || number != amount { show(amount) } }
                .accessibilityLabel(label)
                .accessibilityAdjustableAction { direction in
                    switch direction {
                    case .increment: onStep(1)
                    case .decrement: onStep(-1)
                    @unknown default: break
                    }
                }
            Button("More", icon: .plus) { onStep(1) }
                .accessibilityHidden(true)
        }
        .buttonStyle(.dazeSmallIcon)
        .padding(.horizontal, 3)
        .frame(minHeight: Theme.Control.height)
        .background(.dazeLane, in: Pill())
    }

    private var number: Int? {
        try? Int(text, format: .number.locale(locale))
    }

    private func finish() {
        show(number.map { onChange($0, false) } ?? amount)
    }

    private func show(_ amount: Int) {
        text = amount.formatted(.number.grouping(.never).locale(locale))
    }
}

/// Picks a time of day as minutes after midnight.
struct TimeOfDayField: View {
    @Environment(\.locale) private var locale

    let label: LocalizedStringKey
    let minuteOfDay: Int
    let onChange: (Int) -> Void

    init(_ label: LocalizedStringKey, minuteOfDay: Int, onChange: @escaping (Int) -> Void) {
        self.label = label
        self.minuteOfDay = minuteOfDay
        self.onChange = onChange
    }

    var body: some View {
        TimeButton(
            label: label, minute: minuteOfDay, context: AlertPhrases(locale: locale).context,
            change: onChange)
    }
}
