import SwiftUI

/// A small field for a whole number, with a stepper.
///
/// Usable numbers are passed on while the person types, so a button pressed next sees
/// them. When they leave the field it shows whatever number was kept.
struct AmountField: View {
    @Environment(\.locale) private var locale
    @ScaledMetric private var width: CGFloat = 56
    @State private var text: String
    @FocusState private var isFocused: Bool

    let label: LocalizedStringResource
    let amount: Int
    /// Takes a number, and whether the person is still typing. Returns what was kept.
    let onChange: (Int, _ isTyping: Bool) -> Int
    let onStep: (_ direction: Int) -> Void

    init(
        _ label: LocalizedStringResource, amount: Int,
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
        HStack(spacing: 2) {
            TextField(text: $text) { Text(label) }
                .labelsHidden()
                .textFieldStyle(.roundedBorder)
                .multilineTextAlignment(.trailing)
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
            Stepper {
                Text(label)
            } onIncrement: {
                onStep(1)
            } onDecrement: {
                onStep(-1)
            }
            .labelsHidden()
            .menuWidth()
        }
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
    let label: LocalizedStringResource
    let minuteOfDay: Int
    let onChange: (Int) -> Void

    init(_ label: LocalizedStringResource, minuteOfDay: Int, onChange: @escaping (Int) -> Void) {
        self.label = label
        self.minuteOfDay = minuteOfDay
        self.onChange = onChange
    }

    var body: some View {
        DatePicker(
            selection: Binding(
                get: { WallTime(minutes: minuteOfDay).gmtDate },
                set: {
                    var time = WallTime(minutes: 0)
                    time.gmtDate = $0
                    onChange(time.minuteOfDay)
                }),
            displayedComponents: .hourAndMinute
        ) {
            Text(label)
        }
        .labelsHidden()
        .menuWidth()
        .environment(\.timeZone, .gmt)
    }
}
