import DazeFFI
import SwiftUI

/// A field and what it finds as it is typed in: what is coming up first, then the past.
struct EventSearch: View {
    @Environment(AppModel.self) private var model
    #if os(iOS)
        @Environment(PhoneCalendar.self) private var phone
    #endif
    @FocusState private var isFocused: Bool
    @State private var query = ""
    /// Nil until the first search is done.
    @State private var found: [OccurrenceView]?
    @State private var pointedID: String?
    @State private var listHeight: CGFloat = 0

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
                    Text("No events found")
                        .foregroundStyle(.dazeMuted)
                        .padding(Theme.Space.xl)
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
            found = events
            pointedID = events.first?.id
        }
    }

    private var field: some View {
        HStack(spacing: Theme.Space.m) {
            Icon(.search).foregroundStyle(.dazeMuted)
            TextField(
                "Find an event", text: $query, prompt: Text("Title, place, person, or note"))
                .textFieldStyle(.plain)
                .font(Theme.Typeface.text(15, .medium))
                .accessibilityLabel("Find an event")
                .focused($isFocused)
                .onSubmit { if let occurrence = pointed { open(occurrence) } }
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

    private func results(_ found: [OccurrenceView]) -> some View {
        ScrollViewReader { proxy in
            ScrollView {
                VStack(spacing: 0) {
                    ForEach(found, id: \.id) { occurrence in
                        SearchRow(occurrence: occurrence, isPointed: occurrence.id == pointedID)
                            .onHover { if $0 { pointedID = occurrence.id } }
                            .onTapGesture { open(occurrence) }
                            .accessibilityAddTraits(.isButton)
                            .accessibilityAction { open(occurrence) }
                    }
                }
                .padding(6)
                .onGeometryChange(for: CGFloat.self, of: \.size.height) { listHeight = $0 }
            }
            #if os(macOS)
                .frame(height: min(listHeight, 380))
            #endif
            .scrollBounceBehavior(.basedOnSize)
            .onChange(of: pointedID) { if let pointedID { proxy.scrollTo(pointedID) } }
        }
    }

    private var pointed: OccurrenceView? { found?.first { $0.id == pointedID } }

    private func move(by step: Int) {
        guard let found, !found.isEmpty else { return }
        let index = found.firstIndex { $0.id == pointedID } ?? -1
        pointedID = found[min(max(index + step, 0), found.count - 1)].id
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

private struct SearchRow: View {
    @Environment(AppModel.self) private var model

    let occurrence: OccurrenceView
    let isPointed: Bool

    var body: some View {
        let context = model.clock.context
        let day = occurrence.days(in: context).lowerBound
        let isPast = occurrence.isPast(nowMs: model.clock.now().ms)
        HStack(spacing: 11) {
            CalendarDot(
                hex: occurrence.color, size: Theme.Event.dot,
                isHollow: occurrence.treatment == .tentative)
            VStack(alignment: .leading, spacing: 1) {
                Text(occurrence.displayTitle)
                    .fontWeight(.semibold)
                    .strikethrough(occurrence.treatment == .declined)
                    .foregroundStyle(isPast ? .dazeMuted : .dazeInk)
                Text(when(day, in: context))
                    .font(Theme.Typeface.note)
                    .foregroundStyle(.dazeMuted)
            }
            .lineLimit(1)
            Spacer(minLength: 0)
        }
        .padding(.horizontal, 10)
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
        return String(localized: "\(date), \(occurrence.timeOfDay(in: context))", comment: "An event's date, then its time.")
    }
}
