import SwiftUI

/// Layout metrics for the time grid and its items, using compact values for narrow multi-day
/// columns on iPhone.
nonisolated enum GridDensity: Sendable {
    case regular, compact

    private var isCompact: Bool { self == .compact }

    // MARK: Columns

    /// Horizontal gap between day columns.
    var gap: CGFloat { isCompact ? 3 : Theme.Grid.gap }
    var laneTop: CGFloat { isCompact ? 12 : Theme.Radius.laneTop }
    var labelWidth: CGFloat { isCompact ? 40 : Theme.Grid.labelWidth }
    /// Horizontal insets inside each day column. The trailing inset reserves a click target for
    /// empty space.
    var leadingInset: CGFloat { isCompact ? 1 : 4 }
    var trailingInset: CGFloat { isCompact ? 1 : 8 }
    /// Horizontal gap between adjacent overlapping blocks.
    var blockGap: CGFloat { isCompact ? 1 : 3 }
    /// Minimum block width before overlapping items collapse into a "+N more" block.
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
    /// Width of the trailing fade mask applied to clipped titles.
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
    /// Width of the edge fade mask on bars continuing past the visible day range.
    var barFade: CGFloat { isCompact ? 10 : 16 }
}

extension EnvironmentValues {
    @Entry var gridDensity = GridDensity.regular
    /// True in the all-day section so bars extending beyond the visible day range fade at their
    /// clipped edges.
    @Entry var fadesContinuingBars = false
}

extension View {
    /// Applies leading and trailing alpha fade masks of the specified widths.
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
    /// Renders a single-line title clipped with a trailing fade instead of an ellipsis.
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
            // Match the title's script direction so its leading characters remain visible and its
            // trailing edge fades.
            .environment(\.layoutDirection, title.readingDirection ?? layoutDirection)
    }
}

extension String {
    /// Writing direction inferred from the first alphabetic scalar, or nil if none exists.
    nonisolated var readingDirection: LayoutDirection? {
        guard let letter = unicodeScalars.first(where: \.properties.isAlphabetic) else { return nil }
        // Unicode ranges for RTL scripts (Hebrew, Arabic, Syriac, Thaana, etc.).
        let isRightToLeft = switch letter.value {
        case 0x0590...0x08FF, 0xFB1D...0xFDFF, 0xFE70...0xFEFF, 0x10800...0x10FFF, 0x1E800...0x1EFFF:
            true
        default: false
        }
        return isRightToLeft ? .rightToLeft : .leftToRight
    }
}

/// Horizontal alpha gradient mask from transparent at the leading edge to opaque.
private struct FadingSide: View {
    let length: CGFloat

    var body: some View {
        LinearGradient(colors: [.clear, .black], startPoint: .leading, endPoint: .trailing)
            .flipsForRightToLeftLayoutDirection(true)
            .frame(width: length)
    }
}
