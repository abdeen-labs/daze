import DazeFFI
import SwiftUI

/// Purely visual timed event block for day/week grids. Scales content by height: title only,
/// title + time, or title + time + location.
struct EventBlock: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast
    @Environment(\.gridDensity) private var density

    let title: String
    let hex: String
    let treatment: EventTreatment
    let time: String
    var location: String?
    let isSelected: Bool
    var isPast = false
    let height: CGFloat
    /// Keeps the top or bottom edge square when the event continues past midnight.
    var continuesBefore = false
    var continuesAfter = false

    /// True when `height` fits at least two lines (title and time). Always false in compact
    /// columns.
    static func hasTimeLine(height: CGFloat, density: GridDensity) -> Bool {
        density == .regular && lines(height: height, density: density) >= 2
    }

    private static func lines(height: CGFloat, density: GridDensity) -> Int {
        max(1, Int((height - 2 * density.eventInset.height) / density.textLine))
    }

    var body: some View {
        let palette = EventPalette(hex: hex, colorScheme, contrast)
        let face = EventFace(palette, treatment: treatment, isPast: isPast, isSelected: isSelected)
        let lines = Self.lines(height: height, density: density)
        SideInsets(leading: density.eventInset.width, trailing: trailingInset) {
            if lines >= 2 { tall(lines: lines) } else { short }
        }
        .font(density.eventFont)
        .foregroundStyle(face.inkStyle)
        .padding(.vertical, lines >= 2 ? density.eventInset.height : 0)
        .frame(
            maxWidth: .infinity, maxHeight: .infinity,
            alignment: lines >= 2 ? .topLeading : .leading
        )
        .background { EventFaceBackground(face: face, shape: shape) }
        .animation(Theme.Motion.hover, value: isSelected)
        .hoverShade(shape)
        .clipShape(shape)
        .contentShape(.rect)
    }

    /// Responsive width fallback: drops time/location first, then fades clipped title text instead
    /// of truncating with an ellipsis.
    private func tall(lines: Int) -> some View {
        let place = lines >= 3 ? location.flatMap { $0.isEmpty ? nil : $0 } : nil
        return ViewThatFits(in: .horizontal) {
            if density == .regular {
                VStack(alignment: .leading, spacing: 0) {
                    widestWord
                    titleText
                        .lineLimit(max(1, min(lines - (place == nil ? 1 : 2), 3)))
                        // Let the time label and widest word drive ViewThatFits width measurement.
                        .frame(idealWidth: 0, maxWidth: .infinity, alignment: .leading)
                    Text(time)
                        .monospacedDigit()
                        .fixedSize()
                    if let place {
                        Text(place)
                            .lineLimit(1)
                            .frame(idealWidth: 0, maxWidth: .infinity, alignment: .leading)
                    }
                }
            }
            VStack(alignment: .leading, spacing: 0) {
                widestWord
                cut(titleText, lines: lines)
                    .frame(
                        minWidth: 0, idealWidth: legibleWidth ?? 0, maxWidth: .infinity,
                        alignment: .leading)
            }
            // Too narrow to wrap cleanly without mid-word breaks: stack one word per line.
            cut(oneWordPerLine.fixedSize(), lines: lines).fadesEnd(of: title)
        }
    }

    private var oneWordPerLine: some View { titleText(title.replacing(" ", with: "\n")) }

    /// Zero-height width probe matching the title's widest word.
    private var widestWord: some View {
        oneWordPerLine
            .fixedSize()
            .hidden()
            .frame(height: 0)
    }

    /// Clips to `lines` whole lines without ellipsis.
    private func cut(_ text: some View, lines: Int) -> some View {
        text
            .fixedSize(horizontal: false, vertical: true)
            .frame(height: CGFloat(lines) * density.textLine, alignment: .top)
            .clipped()
    }

    private var short: some View {
        ViewThatFits(in: .horizontal) {
            if !time.isEmpty, density == .regular {
                HStack(spacing: Theme.Space.s) {
                    titleText
                    Text(time).monospacedDigit()
                }
                .fixedSize()
            }
            titleText
                .fixedSize(horizontal: legibleWidth == nil, vertical: false)
                .frame(
                    minWidth: legibleWidth, idealWidth: legibleWidth, maxWidth: .infinity,
                    alignment: .leading)
            titleText.fadesEnd(of: title)
        }
        .lineLimit(1)
    }

    /// Minimum width at which truncated titles use an ellipsis instead of fading; nil in compact
    /// columns.
    private var legibleWidth: CGFloat? {
        density == .compact ? nil : Theme.Event.legibleWidth
    }

    private var trailingInset: CGFloat { density == .compact ? 1 : Theme.Space.xs }

    private var titleText: some View { titleText(title) }

    private func titleText(_ title: String) -> some View {
        Text(title)
            .fontWeight(.bold)
            .strikethrough(treatment == .declined)
    }

    private var shape: UnevenRoundedRectangle {
        let radius = min(density.blockRadius, height / 2)
        let top = continuesBefore ? 0 : radius
        let bottom = continuesAfter ? 0 : radius
        return UnevenRoundedRectangle(
            topLeadingRadius: top, bottomLeadingRadius: bottom, bottomTrailingRadius: bottom,
            topTrailingRadius: top)
    }
}

/// Horizontal padding around an event's text, reduced on very narrow events to leave more room
/// for the title.
private struct SideInsets: Layout {
    let leading: CGFloat
    let trailing: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        guard let text = subviews.first else { return .zero }
        guard let width = proposal.width, width.isFinite else {
            let size = text.sizeThatFits(proposal)
            return CGSize(width: size.width + leading + trailing, height: size.height)
        }
        return CGSize(width: width, height: text.sizeThatFits(inner(width, proposal.height)).height)
    }

    func placeSubviews(
        in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()
    ) {
        subviews.first?.place(
            at: CGPoint(x: bounds.minX + inset(bounds.width), y: bounds.minY),
            proposal: inner(bounds.width, bounds.height))
    }

    private func inset(_ width: CGFloat) -> CGFloat { min(leading, width / 4) }

    private func inner(_ width: CGFloat, _ height: CGFloat?) -> ProposedViewSize {
        ProposedViewSize(width: max(0, width - inset(width) - trailing), height: height)
    }
}
