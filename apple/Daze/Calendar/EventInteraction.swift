#if os(macOS)
    import DazeFFI
    import SwiftUI

    /// What every drawn event does, wherever it is drawn: a click selects it and opens its
    /// details, a double-click edits it, a right-click offers the rest, and VoiceOver reads
    /// it as one element.
    private struct EventInteraction: ViewModifier {
        @Environment(AppModel.self) private var model

        let occurrence: OccurrenceView
        /// The day the click counts for, which the keyboard continues from.
        let day: Day
        let anchor: DetailPresentation.Anchor
        let isSelected: Bool
        let isDetailOpen: Bool

        func body(content: Content) -> some View {
            content
                .onTapGesture {
                    model.click(occurrence, count: currentClickCount, on: day, anchor: anchor)
                }
                .contextMenu { EventMenuItems(occurrence: occurrence, open: open) }
                .sideCard(isPresented: isPresented) {
                    EventCard(occurrence: occurrence)
                        .frame(width: Theme.Card.width)
                }
                .help(occurrence.displayTitle)
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(
                    occurrence.accessibilityDescription(
                        calendarName: model.calendar(id: occurrence.calendarId)?.name,
                        in: model.clock.context))
                .accessibilityAddTraits(isSelected ? [.isButton, .isSelected] : .isButton)
                .accessibilityAction { open() }
                .accessibilityActions {
                    if occurrence.canEdit {
                        Button("Edit") { model.edit(occurrence) }
                        Button("Delete") { model.delete(occurrence) }
                    }
                }
        }

        private func open() {
            model.select(occurrence, on: day)
            model.openDetail = DetailPresentation(occurrenceID: occurrence.id, anchor: anchor)
        }

        private var isPresented: Binding<Bool> {
            Binding {
                isDetailOpen
            } set: { shown in
                let own = DetailPresentation(occurrenceID: occurrence.id, anchor: anchor)
                if !shown, model.openDetail == own { model.openDetail = nil }
            }
        }
    }

    extension View {
        func eventInteraction(
            _ occurrence: OccurrenceView, on day: Day, anchor: DetailPresentation.Anchor,
            isSelected: Bool, isDetailOpen: Bool
        ) -> some View {
            modifier(
                EventInteraction(
                    occurrence: occurrence, day: day, anchor: anchor, isSelected: isSelected,
                    isDetailOpen: isDetailOpen))
        }
    }
#endif
