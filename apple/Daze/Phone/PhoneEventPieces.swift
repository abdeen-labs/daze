#if os(iOS)
    import DazeFFI
    import SwiftUI

    /// An event as a bar in its color, its time at the end: the list under a month.
    struct PhoneEventBar: View {
        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone
        @Environment(\.colorScheme) private var colorScheme
        @Environment(\.colorSchemeContrast) private var contrast
        @Environment(\.dynamicTypeSize) private var typeSize

        let row: Agenda.Row

        var body: some View {
            let occurrence = row.occurrence
            let face = EventFace(
                EventPalette(hex: occurrence.color, colorScheme, contrast),
                treatment: occurrence.treatment,
                isPast: occurrence.isPast(nowMs: model.clock.now().ms))
            let layout =
                typeSize.isAccessibilitySize
                ? AnyLayout(VStackLayout(alignment: .leading, spacing: Theme.Space.xxs))
                : AnyLayout(HStackLayout(spacing: Theme.Space.m))
            Button {
                phone.open(occurrence)
            } label: {
                layout {
                    Text(occurrence.displayTitle)
                        .font(Theme.Typeface.text(13, .bold))
                        .strikethrough(occurrence.treatment == .declined)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    Text(row.time.wording(in: model.clock.context))
                        .font(Theme.Typeface.text(11, .medium, relativeTo: .subheadline))
                        .monospacedDigit()
                }
                .multilineTextAlignment(.leading)
                .foregroundStyle(face.inkStyle)
                .padding(.horizontal, Theme.Space.xl)
                .padding(.vertical, 10)
                .frame(minHeight: 44)
                .background {
                    EventFaceBackground(face: face, shape: RoundedRectangle(cornerRadius: 20))
                }
                .contentShape(.rect(cornerRadius: 20))
            }
            .buttonStyle(.plain)
            .phoneEventAccessibility(occurrence)
            .contextMenu { EventMenuItems(occurrence: occurrence) { phone.open(occurrence) } }
        }
    }

    /// An event as a bar or a line, in the wide month and above the time grid.
    struct PhoneEventChip: View {
        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone
        /// Only above the time grid, where a chip can be dragged.
        @Environment(GridDragSession.self) private var session: GridDragSession?

        let occurrence: OccurrenceView
        let segment: WeekLayout.Segment
        /// Without its words, where only the beginning of its day shows.
        var isPeek = false

        var body: some View {
            // A narrow column has no room for a time next to the title.
            EventChip(
                title: isPeek ? "" : occurrence.displayTitle, hex: occurrence.color,
                treatment: occurrence.treatment, time: nil, isBar: segment.isBar,
                isSelected: false, isPast: occurrence.isPast(nowMs: model.clock.now().ms),
                continuesBefore: segment.continuesBefore, continuesAfter: segment.continuesAfter)
                .onTapGesture {
                    // The finger that let go of an event isn't tapping it.
                    if session?.drag == nil { phone.open(occurrence) }
                }
                .phoneEventAccessibility(occurrence)
        }
    }

    struct PhoneMoreButton: View {
        let count: Int
        let action: () -> Void

        var body: some View {
            Button(action: action) {
                Text("+\(count) more")
                    .font(Theme.Typeface.event)
                    .foregroundStyle(.dazeMuted)
                    .lineLimit(1)
                    .minimumScaleFactor(0.7)
                    .padding(.leading, Theme.Space.m)
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
                    .contentShape(.rect)
            }
            .buttonStyle(.plain)
        }
    }

    /// Days in VoiceOver's words.
    enum PhoneDayWording {
        static func name(of day: Day, isToday: Bool, in context: DateContext) -> Text {
            let date = context.format(
                day, context.style.weekday(.wide).month(.wide).day().year())
            return isToday ? Text("Today, \(date)") : Text(date)
        }

        static func count(_ events: Int) -> Text {
            Text(
                "^[\(events) event](inflect: true)",
                comment: "VoiceOver: how many events a day has.")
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
