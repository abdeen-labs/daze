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
    let height: CGFloat
    /// The event runs on past this edge, so that end stays square.
    var continuesBefore = false
    var continuesAfter = false

    /// Whether a block this tall has a line for the time below its title.
    static func hasTimeLine(height: CGFloat) -> Bool { lines(height: height) >= 2 }

    private static func lines(height: CGFloat) -> Int {
        let room = height - 2 * Theme.Event.blockInset - 2 * Theme.Space.xxs
        return max(1, Int(room / Theme.Event.textLine))
    }

    var body: some View {
        let palette = EventPalette(hex: hex, colorScheme, contrast)
        let lines = Self.lines(height: height)
        Group {
            if lines >= 2 { tall(palette, lines: lines) } else { short(palette) }
        }
        .font(Theme.Typeface.event)
        .foregroundStyle(titleStyle(palette))
        .padding(.vertical, lines >= 2 ? Theme.Space.xxs : 0)
        .padding(.leading, 2 * Theme.Space.xs + Theme.Event.barWidth)
        .padding(.trailing, Theme.Space.xxs)
        .frame(
            maxWidth: .infinity, maxHeight: .infinity,
            alignment: lines >= 2 ? .topLeading : .leading
        )
        .overlay(alignment: .leading) {
            EventBar(color: isSelected ? palette.selectedText.color : palette.mark.color)
                .opacity(treatment == .declined ? 0.5 : 1)
                .padding(.vertical, Theme.Event.barInset)
                .padding(.leading, Theme.Space.xs)
        }
        .background { background(palette) }
        .clipShape(shape)
        .padding(Theme.Event.blockInset)
        .contentShape(.rect)
    }

    /// The time goes first when there isn't the width for all of it, then the title is cut
    /// off at the edge of the block instead of shrinking to an ellipsis.
    private func tall(_ palette: EventPalette, lines: Int) -> some View {
        let place = lines >= 3 ? location.flatMap { $0.isEmpty ? nil : $0 } : nil
        return ViewThatFits(in: .horizontal) {
            VStack(alignment: .leading, spacing: 0) {
                titleText
                    .lineLimit(max(1, min(lines - (place == nil ? 1 : 2), 3)))
                    // Only the time decides whether this fits.
                    .frame(idealWidth: 0, maxWidth: .infinity, alignment: .leading)
                Text(time)
                    .monospacedDigit()
                    .fixedSize()
                    .foregroundStyle(detailStyle(palette))
                if let place {
                    Text(place)
                        .lineLimit(1)
                        .foregroundStyle(detailStyle(palette))
                        .frame(idealWidth: 0, maxWidth: .infinity, alignment: .leading)
                }
            }
            cut(titleText, lines: lines)
                .frame(
                    minWidth: 0, idealWidth: Theme.Event.legibleWidth, maxWidth: .infinity,
                    alignment: .leading)
            // Too narrow to wrap without breaking words apart: one word a line.
            cut(titleText(title.replacing(" ", with: "\n")).fixedSize(), lines: lines)
                .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
        }
    }

    /// As many whole lines as fit, with no ellipsis.
    private func cut(_ text: some View, lines: Int) -> some View {
        text
            .fixedSize(horizontal: false, vertical: true)
            .frame(height: CGFloat(lines) * Theme.Event.textLine, alignment: .top)
            .clipped()
    }

    private func short(_ palette: EventPalette) -> some View {
        ViewThatFits(in: .horizontal) {
            if !time.isEmpty {
                HStack(spacing: Theme.Space.s) {
                    titleText
                    Text(time)
                        .monospacedDigit()
                        .foregroundStyle(detailStyle(palette))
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
        }
        .lineLimit(1)
    }

    private var titleText: some View { titleText(title) }

    private func titleText(_ title: String) -> some View {
        Text(title)
            .fontWeight(.semibold)
            .strikethrough(treatment == .declined)
    }

    private func background(_ palette: EventPalette) -> some View {
        EventChipBackground(
            palette: palette, treatment: treatment, isBar: true, isSelected: isSelected,
            shape: shape
        )
        .background {
            // Something to read against where the fill leaves the hour lines showing.
            if treatment == .declined || treatment == .free { shape.fill(.background) }
        }
    }

    private var shape: UnevenRoundedRectangle {
        let top = continuesBefore ? 0 : Theme.Radius.block
        let bottom = continuesAfter ? 0 : Theme.Radius.block
        return UnevenRoundedRectangle(
            topLeadingRadius: top, bottomLeadingRadius: bottom, bottomTrailingRadius: bottom,
            topTrailingRadius: top)
    }

    private func titleStyle(_ palette: EventPalette) -> AnyShapeStyle {
        if isSelected { return AnyShapeStyle(palette.selectedText.color) }
        switch treatment {
        case .declined: return AnyShapeStyle(.secondary)
        case .free: return AnyShapeStyle(.primary)
        case .normal, .tentative: return AnyShapeStyle(palette.text.color)
        }
    }

    private func detailStyle(_ palette: EventPalette) -> AnyShapeStyle {
        if isSelected { return AnyShapeStyle(palette.selectedText.color) }
        switch treatment {
        case .declined, .free: return AnyShapeStyle(.secondary)
        case .normal, .tentative: return AnyShapeStyle(palette.detail.color)
        }
    }
}
