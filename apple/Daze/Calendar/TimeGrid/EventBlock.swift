import DazeFFI
import SwiftUI

/// Purely visual timed event block for day/week grids. Scales content by height: title only,
/// title + time, or title + time + location.
struct EventBlock: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast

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

    /// True when `height` fits at least two lines (title + time).
    static func hasTimeLine(height: CGFloat) -> Bool { lines(height: height) >= 2 }

    private static func lines(height: CGFloat) -> Int {
        max(1, Int((height - 2 * Theme.Event.inset.height) / Theme.Event.textLine))
    }

    var body: some View {
        let palette = EventPalette(hex: hex, colorScheme, contrast)
        let face = EventFace(palette, treatment: treatment, isPast: isPast, isSelected: isSelected)
        let lines = Self.lines(height: height)
        SideInsets(leading: Theme.Event.inset.width, trailing: Theme.Space.xs) {
            if lines >= 2 { tall(lines: lines) } else { short }
        }
        .font(Theme.Typeface.event)
        .foregroundStyle(face.inkStyle)
        .padding(.vertical, lines >= 2 ? Theme.Event.inset.height : 0)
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
            VStack(alignment: .leading, spacing: 0) {
                widestWord
                cut(titleText, lines: lines)
                    .frame(
                        minWidth: 0, idealWidth: Theme.Event.legibleWidth, maxWidth: .infinity,
                        alignment: .leading)
            }
            // Too narrow to wrap cleanly without mid-word breaks: stack one word per line.
            cut(oneWordPerLine.fixedSize(), lines: lines)
                .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
                .fadesOut()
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
            .frame(height: CGFloat(lines) * Theme.Event.textLine, alignment: .top)
            .clipped()
    }

    private var short: some View {
        ViewThatFits(in: .horizontal) {
            if !time.isEmpty {
                HStack(spacing: Theme.Space.s) {
                    titleText
                    Text(time).monospacedDigit()
                }
                .fixedSize()
            }
            titleText
                .frame(
                    minWidth: Theme.Event.legibleWidth, idealWidth: Theme.Event.legibleWidth,
                    maxWidth: .infinity, alignment: .leading)
            titleText
                .fixedSize()
                .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
                .fadesOut()
        }
        .lineLimit(1)
    }

    private var titleText: some View { titleText(title) }

    private func titleText(_ title: String) -> some View {
        Text(title)
            .fontWeight(.bold)
            .strikethrough(treatment == .declined)
    }

    private var shape: UnevenRoundedRectangle {
        let radius = min(Theme.Radius.block, height / 2)
        let top = continuesBefore ? 0 : radius
        let bottom = continuesAfter ? 0 : radius
        return UnevenRoundedRectangle(
            topLeadingRadius: top, bottomLeadingRadius: bottom, bottomTrailingRadius: bottom,
            topTrailingRadius: top)
    }
}

extension View {
    /// Applies a trailing horizontal fade mask for overflowing text.
    fileprivate func fadesOut() -> some View {
        mask {
            HStack(spacing: 0) {
                Rectangle()
                LinearGradient(colors: [.black, .clear], startPoint: .leading, endPoint: .trailing)
                    .frame(width: 14)
            }
        }
    }
}

/// Space beside an event's text. A very narrow event gets less of it, which leaves room for more of
/// the title.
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
