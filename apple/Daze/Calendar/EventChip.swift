import DazeFFI
import SwiftUI

/// An event in the month grid or a day's list: a bar for all-day and multi-day events, a
/// line with a dot, a title and a time for the rest. Drawing only; `EventInteraction` adds
/// what clicking does.
struct EventChip: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast

    let title: String
    let hex: String
    let treatment: EventTreatment
    /// The start time, when the chip shows one.
    let time: String?
    let isBar: Bool
    let isSelected: Bool
    /// The bar runs on past this edge, so that end stays square.
    var continuesBefore = false
    var continuesAfter = false

    var body: some View {
        let palette = EventPalette(hex: hex, colorScheme, contrast)
        HStack(spacing: 0) {
            mark(palette)
            Text(title)
                .fontWeight(.medium)
                .strikethrough(treatment == .declined)
                .foregroundStyle(titleStyle(palette))
                .truncationMode(.tail)
            // At the far end of a long bar a start time would look like the end's.
            if !isBar { Spacer(minLength: Theme.Space.xs) }
            if let time {
                Text(time)
                    .monospacedDigit()
                    .foregroundStyle(timeStyle(palette))
                    .fixedSize()
                    .padding(.leading, isBar ? Theme.Space.s : 0)
            }
            if isBar { Spacer(minLength: 0) }
        }
        .font(Theme.Typeface.event)
        .lineLimit(1)
        .padding(.trailing, isBar ? Theme.Space.s : Theme.Space.xs)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background {
            EventChipBackground(
                palette: palette, treatment: treatment, isBar: isBar, isSelected: isSelected,
                shape: shape)
        }
        .contentShape(shape)
    }

    /// Titles start at the same place behind either mark.
    @ViewBuilder private func mark(_ palette: EventPalette) -> some View {
        let color = isSelected ? palette.selectedText.color : palette.mark.color
        if isBar {
            EventBar(color: color)
                .opacity(treatment == .declined ? 0.5 : 1)
                .padding(.vertical, Theme.Space.xs)
                .padding(.leading, Theme.Space.xs)
                .padding(.trailing, Theme.Space.s)
        } else {
            EventDot(treatment: treatment, color: color)
                .padding(.leading, Theme.Space.xxs)
                .padding(.trailing, Theme.Space.xs)
        }
    }

    private var shape: UnevenRoundedRectangle {
        let leading = continuesBefore ? 0 : Theme.Radius.chip
        let trailing = continuesAfter ? 0 : Theme.Radius.chip
        return UnevenRoundedRectangle(
            topLeadingRadius: leading, bottomLeadingRadius: leading,
            bottomTrailingRadius: trailing, topTrailingRadius: trailing)
    }

    private func titleStyle(_ palette: EventPalette) -> AnyShapeStyle {
        if isSelected { return AnyShapeStyle(palette.selectedText.color) }
        if treatment == .declined { return AnyShapeStyle(.secondary) }
        return isBar && treatment != .free
            ? AnyShapeStyle(palette.text.color) : AnyShapeStyle(.primary)
    }

    private func timeStyle(_ palette: EventPalette) -> AnyShapeStyle {
        if isSelected { return AnyShapeStyle(palette.selectedText.color) }
        return isBar && treatment != .declined && treatment != .free
            ? AnyShapeStyle(palette.detail.color) : AnyShapeStyle(.secondary)
    }
}

/// The fill, stripes or outline that show an event's treatment, for chips and blocks.
struct EventChipBackground: View {
    let palette: EventPalette
    let treatment: EventTreatment
    let isBar: Bool
    let isSelected: Bool
    let shape: UnevenRoundedRectangle

    var body: some View {
        if isSelected {
            shape.fill(palette.selectedFill.color)
        } else if isBar {
            switch treatment {
            case .normal:
                shape.fill(palette.fill.color)
            case .tentative:
                shape.fill(palette.fill.color)
                    .overlay {
                        // Stripes lighter than the fill, so they never cost the text contrast.
                        DiagonalStripes()
                            .stroke(palette.stripe.color, lineWidth: Theme.Event.stripe)
                            .clipShape(shape)
                    }
                    .overlay { shape.strokeBorder(palette.mark.color.opacity(0.6), lineWidth: Theme.Event.outline) }
            case .declined:
                shape.strokeBorder(.tertiary, style: StrokeStyle(lineWidth: Theme.Event.outline, dash: [3, 2]))
            case .free:
                shape.strokeBorder(palette.mark.color, lineWidth: Theme.Event.outline)
            }
        }
    }
}

/// The mark in front of a timed event.
struct EventDot: View {
    let treatment: EventTreatment
    let color: Color

    var body: some View {
        ZStack {
            switch treatment {
            case .normal:
                Circle().fill(color)
            case .tentative:
                Circle().strokeBorder(color, lineWidth: Theme.Event.hollowDotLine)
                Circle().fill(color)
                    .mask(alignment: .leading) { Rectangle().frame(width: Theme.Event.dot / 2) }
            case .declined, .free:
                Circle().strokeBorder(color, lineWidth: Theme.Event.hollowDotLine)
            }
        }
        .frame(width: Theme.Event.dot, height: Theme.Event.dot)
    }
}

private nonisolated struct DiagonalStripes: Shape {
    func path(in rect: CGRect) -> Path {
        var path = Path()
        let spacing = Theme.Event.stripeSpacing
        for x in stride(from: rect.minX - rect.height, to: rect.maxX, by: spacing) {
            path.move(to: CGPoint(x: x, y: rect.maxY))
            path.addLine(to: CGPoint(x: x + rect.height, y: rect.minY))
        }
        return path
    }
}

#if DEBUG
    #Preview("Chips") {
        let colors = ["#1A73E8", "#F6BF26", "#33B679", "#D50000", "#8E24AA", "#000000", "#FFFFFF"]
        Grid(horizontalSpacing: 8, verticalSpacing: 4) {
            ForEach(colors, id: \.self) { hex in
                GridRow {
                    EventChip(title: "Normal", hex: hex, treatment: .normal, time: nil, isBar: true, isSelected: false)
                    EventChip(title: "Tentative", hex: hex, treatment: .tentative, time: nil, isBar: true, isSelected: false)
                    EventChip(title: "Declined", hex: hex, treatment: .declined, time: nil, isBar: true, isSelected: false)
                    EventChip(title: "Free", hex: hex, treatment: .free, time: nil, isBar: true, isSelected: false)
                    EventChip(title: "Selected", hex: hex, treatment: .normal, time: nil, isBar: true, isSelected: true)
                }
                .frame(width: 110, height: 17)
                GridRow {
                    EventChip(title: "Normal", hex: hex, treatment: .normal, time: "9 AM", isBar: false, isSelected: false)
                    EventChip(title: "Tentative", hex: hex, treatment: .tentative, time: "9 AM", isBar: false, isSelected: false)
                    EventChip(title: "Declined", hex: hex, treatment: .declined, time: "9 AM", isBar: false, isSelected: false)
                    EventChip(title: "Free", hex: hex, treatment: .free, time: "9 AM", isBar: false, isSelected: false)
                    EventChip(title: "Selected", hex: hex, treatment: .normal, time: "9 AM", isBar: false, isSelected: true)
                }
                .frame(width: 110, height: 17)
            }
        }
        .padding()
    }
#endif
