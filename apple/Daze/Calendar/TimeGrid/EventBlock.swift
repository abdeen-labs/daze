import DazeFFI
import SwiftUI

/// A timed event in the day and week views. Drawing only, like `EventChip`. A short block
/// shows its title; a taller one adds the time and then the location.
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
    /// The event runs on past this edge, so that end stays square.
    var continuesBefore = false
    var continuesAfter = false

    /// Whether a block this tall has a line for the time below its title.
    static func hasTimeLine(height: CGFloat) -> Bool { lines(height: height) >= 2 }

    private static func lines(height: CGFloat) -> Int {
        max(1, Int((height - 2 * Theme.Event.inset.height) / Theme.Event.textLine))
    }

    var body: some View {
        let palette = EventPalette(hex: hex, colorScheme, contrast)
        let face = EventFace(palette, treatment: treatment, isPast: isPast, isSelected: isSelected)
        let lines = Self.lines(height: height)
        Group {
            if lines >= 2 { tall(lines: lines) } else { short }
        }
        .font(Theme.Typeface.event)
        .foregroundStyle(face.inkStyle)
        .padding(.vertical, lines >= 2 ? Theme.Event.inset.height : 0)
        .padding(.leading, Theme.Event.inset.width)
        .padding(.trailing, Theme.Space.xs)
        .frame(
            maxWidth: .infinity, maxHeight: .infinity,
            alignment: lines >= 2 ? .topLeading : .leading
        )
        .background { EventFaceBackground(face: face, shape: shape) }
        .clipShape(shape)
        .contentShape(.rect)
    }

    /// The time goes first when there isn't the width for all of it, then the title
    /// fades out at the edge of the block instead of shrinking to an ellipsis.
    private func tall(lines: Int) -> some View {
        let place = lines >= 3 ? location.flatMap { $0.isEmpty ? nil : $0 } : nil
        return ViewThatFits(in: .horizontal) {
            VStack(alignment: .leading, spacing: 0) {
                widestWord
                titleText
                    .lineLimit(max(1, min(lines - (place == nil ? 1 : 2), 3)))
                    // The time and the widest word decide whether this fits.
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
            // Too narrow to wrap without breaking words apart: one word a line.
            cut(oneWordPerLine.fixedSize(), lines: lines)
                .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
                .fadesOut()
        }
    }

    private var oneWordPerLine: some View { titleText(title.replacing(" ", with: "\n")) }

    /// As wide as the title's widest word, and nothing to see.
    private var widestWord: some View {
        oneWordPerLine
            .fixedSize()
            .hidden()
            .frame(height: 0)
    }

    /// As many whole lines as fit, with no ellipsis.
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
    /// Fades text that runs past the end of its space.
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
