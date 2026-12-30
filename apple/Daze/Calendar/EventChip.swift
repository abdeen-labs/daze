import DazeFFI
import SwiftUI

/// An event on one line: a bar for all-day and longer events, or a dot, title, and time for the rest.
/// Drawing only; `eventInteraction` adds what it does.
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
    var isPast = false
    /// The bar runs on past this edge, so that end stays square.
    var continuesBefore = false
    var continuesAfter = false

    var body: some View {
        let palette = EventPalette(hex: hex, colorScheme, contrast)
        let face = EventFace(palette, treatment: treatment, isPast: isPast, isSelected: isSelected)
        let isFilled = isBar || isSelected
        HStack(spacing: Theme.Space.s) {
            if !isFilled {
                CalendarDot(hex: hex, size: 8, isHollow: treatment == .tentative)
                    .opacity(isPast || treatment == .declined ? 0.45 : 1)
            }
            Text(title)
                .fontWeight(isFilled ? .bold : .semibold)
                .strikethrough(treatment == .declined)
                .truncationMode(.tail)
            // At the far end of a long bar a start time would look like the end's.
            if !isBar { Spacer(minLength: 0) }
            if let time {
                Text(time)
                    .monospacedDigit()
                    .foregroundStyle(isFilled ? face.inkStyle : AnyShapeStyle(.dazeMuted))
                    .fixedSize()
            }
            if isBar { Spacer(minLength: 0) }
        }
        .font(Theme.Typeface.event)
        .lineLimit(1)
        .foregroundStyle(isFilled ? face.inkStyle : plainInk)
        .padding(.leading, isBar ? 11 : isSelected ? Theme.Space.s : Theme.Space.xs)
        .padding(.trailing, isBar ? Theme.Space.m : Theme.Space.xs)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background { if isFilled { EventFaceBackground(face: face, shape: shape) } }
        .contentShape(shape)
    }

    private var plainInk: AnyShapeStyle {
        isPast || treatment == .declined ? AnyShapeStyle(.dazeMuted) : AnyShapeStyle(.dazeInk)
    }

    /// Fully round ends, whatever the height: a radius is never more than half of it.
    private var shape: UnevenRoundedRectangle {
        let leading: CGFloat = continuesBefore ? 0 : 20
        let trailing: CGFloat = continuesAfter ? 0 : 20
        return UnevenRoundedRectangle(
            topLeadingRadius: leading, bottomLeadingRadius: leading,
            bottomTrailingRadius: trailing, topTrailingRadius: trailing, style: .circular)
    }
}

#if DEBUG
    #Preview("Chips") {
        let colors = ["#1A73E8", "#F6BF26", "#33B679", "#D50000", "#8E24AA", "#000000", "#FFFFFF"]
        let kinds: [(String, EventTreatment)] = [
            ("Normal", .normal), ("Tentative", .tentative), ("Declined", .declined), ("Free", .free),
        ]
        Grid(horizontalSpacing: 8, verticalSpacing: 4) {
            ForEach(colors, id: \.self) { hex in
                ForEach([true, false], id: \.self) { isBar in
                    GridRow {
                        ForEach(kinds, id: \.0) { name, treatment in
                            EventChip(
                                title: name, hex: hex, treatment: treatment,
                                time: isBar ? nil : "9 AM", isBar: isBar, isSelected: false)
                        }
                        EventChip(
                            title: "Selected", hex: hex, treatment: .normal, time: nil, isBar: isBar,
                            isSelected: true)
                    }
                    .frame(width: 120, height: 22)
                }
            }
        }
        .padding()
    }
#endif
