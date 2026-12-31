import SwiftUI

/// Preset calendar color swatches paired with a custom color picker.
struct CalendarColorPicker: View {
    let hex: String
    let onChange: (String) -> Void

    var body: some View {
        Group {
            #if os(macOS)
                HStack(spacing: 4) { choices }
            #else
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 44), alignment: .leading)]) { choices }
                    // Offset the tap-target padding so the first swatch aligns with the leading edge.
                    .padding(.leading, -7)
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
        private static let size: CGFloat = 20
        private static let target: CGFloat = 22
    #else
        private static let size: CGFloat = 30
        private static let target: CGFloat = 44
    #endif

    let color: CalendarColor
    let isSelected: Bool
    let action: () -> Void

    var body: some View {
        let fill = CalendarTone.tone(of: color.hex)
        Button(action: action) {
            Circle()
                .fill(fill.color)
                .frame(width: Self.size, height: Self.size)
                .overlay {
                    if isSelected {
                        Icon(.check, size: Self.size * 0.6)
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

/// Debounces color changes from the system color panel, which emits continuously while dragging.
private struct CustomColorWell: View {
    @Environment(\.self) private var environment
    @State private var picked: Color?

    #if os(macOS)
        private static let size: CGFloat = 28
        private static let target: CGFloat = 28
    #else
        private static let size: CGFloat = 30
        private static let target: CGFloat = 44
    #endif

    let hex: String
    let onChange: (String) -> Void

    var body: some View {
        Icon(.palette, size: 16)
            .foregroundStyle(.dazeInk)
            .frame(width: Self.size, height: Self.size)
            .background(.dazeLane, in: .circle)
            .accessibilityHidden(true)
            // Invisible system ColorPicker overlay that triggers the native color panel on tap.
            .overlay { well.opacity(0.02).clipShape(.circle) }
            .frame(width: Self.target, height: Self.target)
    }

    private var well: some View {
        ColorPicker(
            "Custom color",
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
