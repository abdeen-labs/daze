import DazeFFI
import SwiftUI

/// Resolved fill, stroke, and text colors for an event based on selection, RSVP treatment,
/// availability, and past state.
nonisolated struct EventFace: Equatable, Sendable {
    let fill: RGB?
    let outline: RGB?
    /// Text color; nil falls back to `.dazeMuted`.
    let ink: RGB?

    init(
        _ palette: EventPalette, treatment: EventTreatment, isPast: Bool = false,
        isSelected: Bool = false
    ) {
        if isSelected {
            (fill, outline, ink) = (palette.fill, nil, palette.text)
            return
        }
        switch treatment {
        case .declined: (fill, outline, ink) = (nil, nil, nil)
        case .tentative where !isPast:
            (fill, outline, ink) = (palette.open, palette.mark, palette.onOpen)
        case .normal, .tentative, .free:
            if isPast {
                (fill, outline, ink) = (palette.past, nil, palette.onPast)
            } else if treatment == .free {
                (fill, outline, ink) = (palette.pale, nil, palette.onPale)
            } else {
                (fill, outline, ink) = (palette.fill, nil, palette.text)
            }
        }
    }

    var inkStyle: AnyShapeStyle {
        ink.map { AnyShapeStyle($0.color) } ?? AnyShapeStyle(.dazeMuted)
    }
}

struct EventFaceBackground<S: InsettableShape>: View {
    @Environment(\.colorSchemeContrast) private var contrast

    let face: EventFace
    let shape: S

    var body: some View {
        if let fill = face.fill { shape.fill(fill.color) }
        if let outline = face.outline {
            shape.strokeBorder(outline.color, lineWidth: Theme.Event.outline)
        } else if contrast == .increased {
            shape.strokeBorder(face.inkStyle, lineWidth: 1)
        }
    }
}

nonisolated extension OccurrenceView {
    func isPast(nowMs: Int64) -> Bool { endMs <= nowMs }
}
