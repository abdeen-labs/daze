#if os(iOS)
    import DazeFFI
    import SwiftUI

    /// Tinted event bar row used in the selected-day list under compact month view.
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
                        .giftForBirthday(occurrence.isBirthday)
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

    /// Event chip wrapper used in wide month view and the iOS time-grid all-day row.
    struct PhoneEventChip: View {
        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone
        /// Present in the all-day row to suppress tap navigation during a drag.
        @Environment(GridDragSession.self) private var session: GridDragSession?

        let occurrence: OccurrenceView
        let segment: WeekLayout.Segment

        var body: some View {
            // Omit inline time label in narrow mobile columns.
            EventChip(
                title: occurrence.displayTitle, hex: occurrence.color,
                treatment: occurrence.treatment, time: nil, isBar: segment.isBar,
                isSelected: false, isPast: occurrence.isPast(nowMs: model.clock.now().ms),
                isBirthday: occurrence.isBirthday,
                continuesBefore: segment.continuesBefore, continuesAfter: segment.continuesAfter)
                .onTapGesture {
                    // Ignore tap if a drag gesture is active.
                    if session?.drag == nil { phone.open(occurrence) }
                }
                .phoneEventAccessibility(occurrence)
        }
    }

    struct PhoneMoreButton: View {
        let count: Int
        /// Space before the text, which lines up with what the day shows above it.
        let inset: CGFloat
        let action: () -> Void

        var body: some View {
            Button(action: action) {
                Text("+\(count) more")
                    .font(Theme.Typeface.event)
                    .foregroundStyle(.dazeMuted)
                    .lineLimit(1)
                    .minimumScaleFactor(0.7)
                    .padding(.leading, inset)
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
                    .contentShape(.rect)
            }
            .buttonStyle(.plain)
        }
    }

    /// Accessibility formatting helpers for day cells.
    enum PhoneDayWording {
        static func name(of day: Day, isToday: Bool, in context: DateContext) -> Text {
            let date = context.format(
                day, context.style.weekday(.wide).month(.wide).day().year())
            return isToday ? Text("Today, \(date)") : Text(date)
        }

        static func count(_ events: Int, reminders: Int = 0) -> Text {
            let events = Text(
                "^[\(events) event](inflect: true)",
                comment: "VoiceOver: number of events on a day.")
            guard reminders > 0 else { return events }
            let count = Text(
                "^[\(reminders) reminder](inflect: true)",
                comment: "VoiceOver: number of reminders on a day.")
            return Text("\(events), \(count)")
        }
    }

    extension View {
        /// Attaches combined VoiceOver label, tap action, and edit/delete actions for an iOS event view.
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
