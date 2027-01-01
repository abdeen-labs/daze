import SwiftUI

/// Sizes of the time grid and its events, which are smaller where a phone shows a whole week in
/// narrow columns.
nonisolated enum GridDensity: Sendable {
    case regular, compact

    private var isCompact: Bool { self == .compact }

    // MARK: Columns

    /// Space between day columns.
    var gap: CGFloat { isCompact ? 3 : Theme.Grid.gap }
    var laneTop: CGFloat { isCompact ? 12 : Theme.Radius.laneTop }
    var labelWidth: CGFloat { isCompact ? 40 : Theme.Grid.labelWidth }
    /// Space between events and the sides of their column. The trailing side leaves room to click
    /// the column itself.
    var leadingInset: CGFloat { isCompact ? 1 : 4 }
    var trailingInset: CGFloat { isCompact ? 1 : 8 }
    /// Space between events side by side.
    var blockGap: CGFloat { isCompact ? 1 : 3 }
    /// The narrowest an event gets before overlapping ones go behind "+N more".
    var leastBlockWidth: CGFloat {
        if isCompact { return 20 }
        #if os(macOS)
            return Theme.Event.legibleWidth
        #else
            return 60
        #endif
    }

    // MARK: Events

    var eventFont: Font { isCompact ? Theme.Typeface.compactEvent : Theme.Typeface.event }
    var hourFont: Font { isCompact ? Theme.Typeface.compactHour : Theme.Typeface.hour }
    /// How much of a title fades out where it is cut off.
    static let textFade: CGFloat = 10
    var textLine: CGFloat { isCompact ? 14 : Theme.Event.textLine }
    var eventInset: CGSize { isCompact ? CGSize(width: 4, height: 3) : Theme.Event.inset }
    var blockRadius: CGFloat { isCompact ? 6 : Theme.Radius.block }
    var reminderChip: CGFloat { isCompact ? 20 : Theme.Reminder.gridChip }
    var check: CGFloat { isCompact ? 12 : Theme.Reminder.check }

    // MARK: All-day bars

    var bar: CGFloat { isCompact ? 21 : Theme.Grid.bar }
    var barSpacing: CGFloat { isCompact ? 3 : Theme.Grid.barSpacing }
    var barInset: CGFloat { isCompact ? 7 : Theme.Event.barInset }
    /// How much of a bar fades out on a side where it continues.
    var barFade: CGFloat { isCompact ? 10 : 16 }
}

extension EnvironmentValues {
    @Entry var gridDensity = GridDensity.regular
    /// True in the all-day section, where a bar that carries on past the days on screen fades out.
    @Entry var fadesContinuingBars = false
}

extension View {
    /// Fades out the leading and trailing ends of a view over these lengths.
    func fadesSides(leading: CGFloat = 0, trailing: CGFloat = 0) -> some View {
        mask {
            HStack(spacing: 0) {
                FadingSide(length: leading)
                Rectangle()
                FadingSide(length: trailing).scaleEffect(x: -1)
            }
        }
    }
}

extension View {
    /// Shows as much of a title as fits and fades out the rest.
    func fadesEnd(of title: String, leastWidth: CGFloat = 0) -> some View {
        modifier(FadingEnd(title: title, leastWidth: leastWidth))
    }
}

private struct FadingEnd: ViewModifier {
    @Environment(\.layoutDirection) private var layoutDirection

    let title: String
    let leastWidth: CGFloat

    func body(content: Content) -> some View {
        content
            .fixedSize()
            .frame(
                minWidth: leastWidth, idealWidth: leastWidth, maxWidth: .infinity,
                alignment: .leading
            )
            .fadesSides(trailing: GridDensity.textFade)
            // A title can read the other way than the interface, and its start is what must show.
            .environment(\.layoutDirection, title.readingDirection ?? layoutDirection)
    }
}

extension String {
    /// The direction of the first letter, or nil without one.
    nonisolated var readingDirection: LayoutDirection? {
        guard let letter = unicodeScalars.first(where: \.properties.isAlphabetic) else { return nil }
        // Hebrew, Arabic, and the other right-to-left scripts.
        let isRightToLeft = switch letter.value {
        case 0x0590...0x08FF, 0xFB1D...0xFDFF, 0xFE70...0xFEFF, 0x10800...0x10FFF, 0x1E800...0x1EFFF:
            true
        default: false
        }
        return isRightToLeft ? .rightToLeft : .leftToRight
    }
}

/// A strip that goes from clear at its leading side to opaque.
private struct FadingSide: View {
    let length: CGFloat

    var body: some View {
        LinearGradient(colors: [.clear, .black], startPoint: .leading, endPoint: .trailing)
            .flipsForRightToLeftLayoutDirection(true)
            .frame(width: length)
    }
}
