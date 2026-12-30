import DazeFFI
import SwiftUI

/// The colors of an event wherever it is drawn. Its kind of time decides them: a confirmed event is
/// filled, one that waits for an answer is outlined, free time is pale, a declined event has only
/// its struck-out title, and one that is over fades.
nonisolated struct EventFace: Equatable, Sendable {
    let fill: RGB?
    let outline: RGB?
    /// Nil for the muted color of the window.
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

/// The fill and outline of an event.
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
