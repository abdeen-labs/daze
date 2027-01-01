import DazeFFI
import SwiftUI

/// Live search field and results list: upcoming events first, then past events, then reminders.
struct EventSearch: View {
    @Environment(AppModel.self) private var model
    #if os(iOS)
        @Environment(PhoneCalendar.self) private var phone
    #endif
    @FocusState private var isFocused: Bool
    @State private var query = ""
    /// Nil before a search completes.
    @State private var found: [Hit]?
    @State private var pointedID: String?

    var body: some View {
        VStack(spacing: 0) {
            #if os(macOS)
                field.frame(height: 50)
            #else
                HStack(spacing: Theme.Space.m) {
                    field
                        .frame(minHeight: Theme.Control.fieldHeight)
                        .background(.dazeLane, in: Pill())
                    Button("Close", icon: .close, action: close)
                        .buttonStyle(DazeButtonStyle(kind: .secondary, isIcon: true))
                }
                .padding(.horizontal, Theme.Space.l)
                .padding(.vertical, Theme.Space.xl)
            #endif
            if let found, !query.trimmingCharacters(in: .whitespaces).isEmpty {
                #if os(macOS)
                    Rectangle().fill(.dazeLine).frame(height: 1)
                #endif
                if found.isEmpty {
                    Text(model.reminders.isConnected ? "No events or reminders found" : "No events found")
                        .foregroundStyle(.dazeMuted)
                        .padding(.horizontal, listInset + rowInset)
                        .padding(.vertical, Theme.Space.xl)
                        .frame(maxWidth: .infinity, alignment: .leading)
                } else {
                    results(found)
                }
            }
        }
        #if os(macOS)
            .frame(width: 400)
        #endif
        .background(.dazeCard)
        .onAppear { isFocused = true }
        .task(id: query) {
            let words = query
            guard !words.trimmingCharacters(in: .whitespaces).isEmpty else {
                found = nil
                return
            }
            try? await Task.sleep(for: .milliseconds(120))
            guard !Task.isCancelled else { return }
            let now = model.clock.now().ms
            let events = await model.perform(.loadEvents) {
                try $0.searchEvents(query: words, nowMs: now, limit: 40)
            }
            guard !Task.isCancelled, let events else { return }
            // Show matching events even if reminder search fails.
            let reminders = try? await model.engine.runReminders {
                try $0.searchReminders(query: words, limit: 20)
            }
            guard !Task.isCancelled else { return }
            let hits = events.map(Hit.event) + (reminders ?? []).map(Hit.reminder)
            Theme.Motion.run {
                found = hits
                // Return opens the first result on a Mac. On iPhone, only a keyboard's arrow
                // keys or a pointer highlight one.
                #if os(macOS)
                    pointedID = hits.first?.id
                #else
                    pointedID = nil
                #endif
            }
        }
    }

    #if os(macOS)
        private static let listHeight: CGFloat = 380
    #else
        private static let listHeight = CGFloat.infinity
    #endif

    private var field: some View {
        HStack(spacing: Theme.Space.m) {
            Icon(.search, size: searchIcon).foregroundStyle(.dazeMuted)
            TextField(
                "Search events", text: $query, prompt: Text("Title, location, guest, or notes"))
                .textFieldStyle(.plain)
                .font(Theme.Typeface.text(15, .medium))
                .accessibilityLabel(
                    model.reminders.isConnected ? "Search events and reminders" : "Search events")
                .focused($isFocused)
                .onSubmit { if let pointed { open(pointed) } }
                .onKeyPress(keys: [.upArrow, .downArrow]) { press in
                    move(by: press.key == .downArrow ? 1 : -1)
                    return .handled
                }
                .onKeyPress(.escape) {
                    close()
                    return .handled
                }
        }
        .padding(.horizontal, Theme.Space.xl)
    }

    private func results(_ found: [Hit]) -> some View {
        ScrollViewReader { proxy in
            FittingScroll(maxHeight: Self.listHeight) {
                VStack(spacing: 0) {
                    let firstReminder = found.first(where: \.isReminder)?.id
                    ForEach(found) { hit in
                        if hit.id == firstReminder {
                            Text("Reminders")
                                .font(Theme.Typeface.note)
                                .foregroundStyle(.dazeMuted)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .padding(.horizontal, rowInset)
                                .padding(.top, Theme.Space.m)
                                .padding(.bottom, Theme.Space.xs)
                                .accessibilityAddTraits(.isHeader)
                        }
                        row(for: hit)
                            .onHover { if $0 { pointedID = hit.id } }
                            .onTapGesture { open(hit) }
                            .accessibilityAddTraits(.isButton)
                            .accessibilityAction { open(hit) }
                            .id(hit.id)
                    }
                }
                .padding(.horizontal, listInset)
                .padding(.vertical, 6)
            }
            .onChange(of: pointedID) { if let pointedID { proxy.scrollTo(pointedID) } }
        }
    }

    @ViewBuilder private func row(for hit: Hit) -> some View {
        switch hit {
        case .event(let occurrence):
            SearchRow(occurrence: occurrence, isPointed: hit.id == pointedID)
        case .reminder(let reminder):
            ReminderSearchRow(reminder: reminder, isPointed: hit.id == pointedID)
        }
    }

    private var pointed: Hit? { found?.first { $0.id == pointedID } }

    private func move(by step: Int) {
        guard let found, !found.isEmpty else { return }
        let index = found.firstIndex { $0.id == pointedID } ?? -1
        pointedID = found[min(max(index + step, 0), found.count - 1)].id
    }

    private func open(_ hit: Hit) {
        switch hit {
        case .event(let occurrence): open(occurrence)
        case .reminder(let reminder):
            #if os(macOS)
                close()
                model.show(reminder)
            #else
                phone.show(reminder)
            #endif
        }
    }

    private func open(_ occurrence: OccurrenceView) {
        #if os(macOS)
            close()
            model.show(
                eventID: occurrence.eventId, key: occurrence.key, startMs: occurrence.startMs)
        #else
            phone.show(occurrence)
        #endif
    }

    private func close() {
        #if os(macOS)
            model.showsSearch = false
        #else
            phone.sheet = nil
        #endif
    }
}

/// Width of the search icon. Result dots are centered in this same width so result titles align
/// with the search text.
private let searchIcon: CGFloat = 18

/// Insets around the results list and inside each row, aligning each row's dot with the search
/// icon (which sits farther in on iPhone because the search field is pill-shaped).
#if os(macOS)
    private let listInset: CGFloat = 6
    private let rowInset: CGFloat = 10
#else
    private let listInset = Theme.Space.l
    private let rowInset = Theme.Space.xl
#endif

private enum Hit: Identifiable {
    case event(OccurrenceView)
    case reminder(ReminderView)

    var id: String {
        switch self {
        case .event(let occurrence): occurrence.id
        case .reminder(let reminder): "reminder/\(reminder.id)/\(reminder.key)"
        }
    }

    var isReminder: Bool { if case .reminder = self { true } else { false } }
}

private struct ReminderSearchRow: View {
    @Environment(AppModel.self) private var model

    let reminder: ReminderView
    let isPointed: Bool

    var body: some View {
        let isDone = model.reminders.isCompleted(reminder)
        let due =
            reminder.dueWording(today: model.clock.today, in: model.clock.context)
            ?? String(localized: "No due date")
        HStack(spacing: Theme.Space.m) {
            ReminderCheck(hex: reminder.color, isOn: isDone, size: 14)
                .frame(width: searchIcon)
            VStack(alignment: .leading, spacing: 1) {
                Text(reminder.displayTitle)
                    .fontWeight(.semibold)
                    .strikethrough(isDone)
                    .foregroundStyle(isDone ? .dazeMuted : .dazeInk)
                Text(due)
                    .font(Theme.Typeface.note)
                    .foregroundStyle(.dazeMuted)
            }
            .lineLimit(1)
            Spacer(minLength: 0)
        }
        .padding(.horizontal, rowInset)
        .padding(.vertical, 7)
        .background {
            if isPointed {
                RoundedRectangle(cornerRadius: Theme.Radius.menuRow).fill(.dazeHighlight)
            }
        }
        .contentShape(.rect)
        .accessibilityElement(children: .combine)
        .accessibilityValue(isDone ? "Completed reminder" : "Reminder")
    }
}

private struct SearchRow: View {
    @Environment(AppModel.self) private var model

    let occurrence: OccurrenceView
    let isPointed: Bool

    var body: some View {
        let context = model.clock.context
        let day = occurrence.days(in: context).lowerBound
        let isPast = occurrence.isPast(nowMs: model.clock.now().ms)
        HStack(spacing: Theme.Space.m) {
            CalendarDot(
                hex: occurrence.color, size: Theme.Event.dot,
                isHollow: occurrence.treatment == .tentative)
                .frame(width: searchIcon)
            VStack(alignment: .leading, spacing: 1) {
                Text(occurrence.displayTitle)
                    .fontWeight(.semibold)
                    .strikethrough(occurrence.treatment == .declined)
                    .giftForBirthday(occurrence.isBirthday)
                    .foregroundStyle(isPast ? .dazeMuted : .dazeInk)
                Text(when(day, in: context))
                    .font(Theme.Typeface.note)
                    .foregroundStyle(.dazeMuted)
            }
            .lineLimit(1)
            Spacer(minLength: 0)
        }
        .padding(.horizontal, rowInset)
        .padding(.vertical, 7)
        .background {
            if isPointed {
                RoundedRectangle(cornerRadius: Theme.Radius.menuRow).fill(.dazeHighlight)
            }
        }
        .contentShape(.rect)
        .accessibilityElement(children: .combine)
    }

    private func when(_ day: Day, in context: DateContext) -> String {
        let style = context.style.weekday(.abbreviated).month(.abbreviated).day()
        let isThisYear = day.components.year == model.clock.today.components.year
        let date = context.format(day, isThisYear ? style : style.year())
        guard occurrence.allDay == nil else { return date }
        return String(localized: "\(date), \(occurrence.timeOfDay(in: context))", comment: "Event date followed by time.")
    }
}
