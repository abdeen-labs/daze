import SwiftUI

/// A small rounded swatch in the calendar's color: filled with a checkmark when the
/// calendar is shown, a ring when it is hidden. The system checkbox always uses the accent
/// color, which couldn't tell calendars apart.
struct CalendarSwatchToggleStyle: ToggleStyle {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast
    @ScaledMetric(relativeTo: .body) private var size: CGFloat = 14

    let hex: String

    func makeBody(configuration: Configuration) -> some View {
        let palette = EventPalette(hex: hex, colorScheme, contrast)
        let shape = RoundedRectangle(cornerRadius: size * 0.3)
        Button {
            configuration.isOn.toggle()
        } label: {
            HStack(spacing: Theme.Space.m) {
                ZStack {
                    if configuration.isOn {
                        shape.fill(palette.mark.color)
                        Image(systemName: "checkmark")
                            .font(.system(size: size * 0.6, weight: .heavy))
                            .foregroundStyle(palette.onMark.color)
                    } else {
                        shape.strokeBorder(
                            palette.mark.color, lineWidth: Theme.Event.hollowDotLine)
                    }
                }
                .frame(width: size, height: size)
                configuration.label
                    .foregroundStyle(configuration.isOn ? .primary : .secondary)
            }
            .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .accessibilityRepresentation {
            Toggle(isOn: configuration.$isOn) { configuration.label }
        }
    }
}
