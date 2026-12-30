#if os(iOS)
    import DazeFFI
    import SwiftUI

    /// An event in the agenda or in the list of a day.
    struct PhoneEventRow: View {
        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone
        @Environment(\.colorScheme) private var colorScheme
        @Environment(\.colorSchemeContrast) private var contrast

        let row: Agenda.Row

        var body: some View {
            let occurrence = row.occurrence
            let isDeclined = occurrence.treatment == .declined
            Button {
                phone.open(occurrence)
            } label: {
                HStack(spacing: Theme.Space.m) {
                    mark
                    VStack(alignment: .leading, spacing: Theme.Space.xxs) {
                        Text(occurrence.displayTitle)
                            .fontWeight(.medium)
                            .strikethrough(isDeclined)
                            .foregroundStyle(isDeclined ? .secondary : .primary)
                            .lineLimit(3)
                        Text(row.time.wording(in: model.clock.context))
                            .font(.subheadline)
                            .monospacedDigit()
                            .foregroundStyle(.secondary)
                        if let location = occurrence.location, !location.isEmpty {
                            Text(location)
                                .font(.subheadline)
                                .foregroundStyle(.secondary)
                                .lineLimit(2)
                        }
                    }
                    Spacer(minLength: 0)
                }
                .multilineTextAlignment(.leading)
                .padding(.vertical, Theme.Space.m)
                .contentShape(.rect)
            }
            .buttonStyle(.plain)
            .phoneEventAccessibility(occurrence)
            .contextMenu {
                if occurrence.canEdit {
                    Button("Edit", systemImage: "pencil") { model.edit(occurrence) }
                    Button("Delete…", systemImage: "trash", role: .destructive) {
                        model.delete(occurrence)
                    }
                }
            }
        }

        /// The same signs as in the grids: filled, striped, or only an outline.
        private var mark: some View {
            let palette = EventPalette(hex: row.occurrence.color, colorScheme, contrast)
            return EventDot(treatment: row.occurrence.treatment, color: palette.mark.color)
                .scaleEffect(1.4)
                .frame(width: Theme.Space.xl)
        }
    }

    extension View {
        /// What VoiceOver says about an event, and what can be done with it.
        func phoneEventAccessibility(_ occurrence: OccurrenceView) -> some View {
            modifier(PhoneEventAccessibility(occurrence: occurrence))
        }
    }

    private struct PhoneEventAccessibility: ViewModifier {
        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone

        let occurrence: OccurrenceView

        func body(content: Content) -> some View {
            content
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(
                    occurrence.accessibilityDescription(
                        calendarName: model.calendar(id: occurrence.calendarId)?.name,
                        in: model.clock.context))
                .accessibilityAddTraits(.isButton)
                .accessibilityAction { phone.open(occurrence) }
                .accessibilityActions {
                    if occurrence.canEdit {
                        Button("Edit") { model.edit(occurrence) }
                        Button("Delete") { model.delete(occurrence) }
                    }
                }
        }
    }
#endif
