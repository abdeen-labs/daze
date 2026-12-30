import SwiftUI

/// A row of good calendar colors, and a color well for any other.
struct CalendarColorPicker: View {
    let hex: String
    let onChange: (String) -> Void

    var body: some View {
        Group {
            #if os(macOS)
                HStack(spacing: 7) { choices }
            #else
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 44))]) { choices }
            #endif
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Color")
    }

    @ViewBuilder private var choices: some View {
        ForEach(CalendarColor.palette) { color in
            ColorSwatch(color: color, isSelected: color.matches(hex)) {
                onChange(color.hex)
            }
        }
        CustomColorWell(hex: hex, onChange: onChange)
    }
}

private struct ColorSwatch: View {
    #if os(macOS)
        private static let size: CGFloat = 18
        private static let target: CGFloat = 18
    #else
        private static let size: CGFloat = 30
        private static let target: CGFloat = 44
    #endif

    let color: CalendarColor
    let isSelected: Bool
    let action: () -> Void

    var body: some View {
        let fill = RGB(hex: color.hex)
        Button(action: action) {
            Circle()
                .fill(fill.color)
                .strokeBorder(.primary.opacity(0.15))
                .frame(width: Self.size, height: Self.size)
                .overlay {
                    if isSelected {
                        Image(systemName: "checkmark")
                            .font(.system(size: Self.size * 0.55, weight: .bold))
                            .foregroundStyle(fill.contrast(with: .white) >= 2.5 ? .white : .black)
                    }
                }
                .frame(width: Self.target, height: Self.target)
                .contentShape(.circle)
        }
        .buttonStyle(.plain)
        .help(Text(color.name))
        .accessibilityLabel(Text(color.name))
        .accessibilityAddTraits(isSelected ? .isSelected : [])
    }
}

/// The system color panel reports every step of a drag, so this waits for a pause before
/// passing a color on.
private struct CustomColorWell: View {
    @Environment(\.self) private var environment
    @State private var picked: Color?

    let hex: String
    let onChange: (String) -> Void

    var body: some View {
        ColorPicker(
            "Custom Color",
            selection: Binding(
                get: { picked ?? RGB(hex: hex).color },
                set: { picked = $0 }),
            supportsOpacity: false
        )
        .labelsHidden()
        .help("Choose another color")
        .task(id: picked) {
            guard let picked else { return }
            try? await Task.sleep(for: .milliseconds(250))
            guard !Task.isCancelled else { return }
            let parts = picked.resolve(in: environment)
            onChange(
                CalendarColor.hex(
                    red: Double(parts.red), green: Double(parts.green), blue: Double(parts.blue)))
            self.picked = nil
        }
    }
}
