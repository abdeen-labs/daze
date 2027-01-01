import DazeFFI
import SwiftUI

/// Single-line event view: a filled bar for all-day/multi-day events, or a dot, title, and start
/// time for timed events. Purely visual; interaction is added by `eventInteraction`.
struct EventChip: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast
    @Environment(\.gridDensity) private var density
    @Environment(\.fadesContinuingBars) private var fades

    let title: String
    let hex: String
    let treatment: EventTreatment
    /// Optional start time label.
    let time: String?
    let isBar: Bool
    let isSelected: Bool
    var isPast = false
    var isBirthday = false
    /// Keeps the leading or trailing edge square when the bar continues across week boundaries. The
    /// all-day section also fades that edge out.
    var continuesBefore = false
    var continuesAfter = false

    var body: some View {
        let palette = EventPalette(hex: hex, colorScheme, contrast)
        let face = EventFace(palette, treatment: treatment, isPast: isPast, isSelected: isSelected)
        let isFilled = isBar || isSelected
        let leadingFade = fades && continuesBefore ? density.barFade : 0
        let trailingFade = fades && continuesAfter ? density.barFade : 0
        HStack(spacing: Theme.Space.s) {
            if !isBar {
                // Keep the dot space when selected so the title doesn't shift horizontally.
                CalendarDot(hex: hex, size: 8, isHollow: treatment == .tentative)
                    .opacity(isSelected ? 0 : isPast || treatment == .declined ? 0.45 : 1)
                    .overlay {
                        Circle().fill(face.inkStyle).padding(1).opacity(isSelected ? 1 : 0)
                    }
            }
            titleLine
            // Keep start time next to the title on multi-day bars so it isn't mistaken for an end time.
            if !isBar { Spacer(minLength: 0) }
            if let time {
                Text(time)
                    .monospacedDigit()
                    .foregroundStyle(isFilled ? face.inkStyle : AnyShapeStyle(.dazeMuted))
                    .fixedSize()
            }
            if isBar { Spacer(minLength: 0) }
        }
        .font(density.eventFont)
        .lineLimit(1)
        .foregroundStyle(isFilled ? face.inkStyle : plainInk)
        .padding(.leading, isBar ? max(density.barInset, leadingFade) : Theme.Space.xs)
        .padding(
            .trailing, isBar && density == .regular ? max(Theme.Space.m, trailingFade) : Theme.Space.xs)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background { if isFilled { EventFaceBackground(face: face, shape: shape) } }
        .animation(Theme.Motion.hover, value: isSelected)
        .hoverShade(shape)
        .fadesSides(leading: leadingFade, trailing: trailingFade)
        .contentShape(shape)
    }

    /// In compact columns a title that does not fit fades out, which shows more of it than an
    /// ellipsis would.
    private var titleLine: some View {
        ViewThatFits(in: .horizontal) {
            if density == .compact {
                titleText.fixedSize()
                titleText.fadesEnd(of: title)
            } else {
                titleText
            }
        }
    }

    private var titleText: some View {
        Text(title)
            .fontWeight(isBar ? .bold : .semibold)
            .strikethrough(treatment == .declined)
            .truncationMode(.tail)
            .giftForBirthday(isBirthday, size: density == .compact ? 11 : Theme.Event.gift)
    }

    private var plainInk: AnyShapeStyle {
        isPast || treatment == .declined ? AnyShapeStyle(.dazeMuted) : AnyShapeStyle(.dazeInk)
    }

    /// Capsule-rounded ends on non-continuing edges (radius clamped to half height by SwiftUI).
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
