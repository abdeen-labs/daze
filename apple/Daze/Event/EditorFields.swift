import DazeFFI
import SwiftUI

/// Everything in the editor below its title: when, the choices most events need, and chips that
/// open the rest.
struct EditorFields: View {
    @State private var opened: Set<ExtraField> = []

    @Bindable var form: EventForm
    /// The other events on the day it starts.
    let others: [OccurrenceView]

    var body: some View {
        VStack(alignment: .leading, spacing: Theme.Editor.sectionSpacing) {
            WhenFields(form: form, others: others)
            CalendarChoice(form: form)
            RepeatFields(form: form)
            AlertFields(form: form)
            ExtraFields(form: form, opened: $opened)
        }
        .onChange(of: form.showsProblems) {
            if form.problem(in: .url) != nil { opened.insert(.link) }
        }
    }
}

/// A small heading over choices that need one.
struct EditorSection<Content: View>: View {
    let title: LocalizedStringKey
    @ViewBuilder let content: Content

    init(_ title: LocalizedStringKey, @ViewBuilder content: () -> Content) {
        self.title = title
        self.content = content()
    }

    var body: some View {
        VStack(alignment: .leading, spacing: Theme.Space.m) {
            Text(title)
                .font(Theme.Typeface.note)
                .foregroundStyle(.dazeMuted)
                .accessibilityAddTraits(.isHeader)
            content
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// A problem, under the field it is about.
struct ProblemText: View {
    let text: String

    init(_ text: String) {
        self.text = text
    }

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: Theme.Space.s) {
            Icon(.alert, size: 15)
            Text(text).fixedSize(horizontal: false, vertical: true)
        }
        .font(Theme.Typeface.strong)
        .foregroundStyle(.dazeDanger)
        .accessibilityElement(children: .combine)
    }
}

// MARK: - When

private struct WhenFields: View {
    @Environment(AppModel.self) private var model

    let form: EventForm
    let others: [OccurrenceView]

    var body: some View {
        VStack(alignment: .leading, spacing: Theme.Space.l) {
            #if os(iOS)
                WeekStrip(day: firstDay, context: form.context, today: model.clock.today)
            #endif
            WrappingEnds {
                dates
            } trailing: {
                Toggle(isOn: Binding(get: { form.isAllDay }, set: form.setAllDay)) {
                    Text("All day")
                }
                .toggleStyle(.dazeSwitch)
                .fixedSize()
            }
            if form.isWithinOneDay {
                TimeRibbon(form: form, others: others)
            } else if !form.isAllDay {
                TimeRangeFields(form: form)
                    .padding(14)
                    .background(.dazeLane, in: .rect(cornerRadius: Theme.Radius.panel))
            }
            if let problem = form.problem(in: .time) { ProblemText(problem) }
        }
    }

    private var firstDay: Binding<Day> {
        Binding {
            form.isAllDay ? form.firstDay : form.start.day
        } set: { day in
            if form.isAllDay {
                form.setFirstDay(day)
            } else {
                form.setStart(WallTime(day: day, minuteOfDay: form.start.minuteOfDay))
            }
        }
    }

    @ViewBuilder private var dates: some View {
        let today = model.clock.today
        let last = form.isAllDay ? form.lastDay : form.end.day
        // All-day events always offer a last day, because nothing else would make them longer.
        let showsLast = form.isAllDay || !form.isWithinOneDay
        HStack(spacing: Theme.Space.s) {
            DateButton(
                label: showsLast ? "Starts" : "Date",
                day: firstDay, context: form.context, today: today, isShort: showsLast)
            if showsLast {
                Text(verbatim: "–").foregroundStyle(.dazeMuted).accessibilityHidden(true)
                DateButton(
                    label: "Ends",
                    day: Binding { last } set: { day in
                        if form.isAllDay {
                            form.setLastDay(day)
                        } else {
                            form.setEnd(WallTime(day: day, minuteOfDay: form.end.minuteOfDay))
                        }
                    }, context: form.context, today: today, isShort: true)
            }
        }
    }
}

/// Two views at the ends of a line, or one above the other when they don't fit.
struct WrappingEnds<Leading: View, Trailing: View>: View {
    @ViewBuilder let leading: Leading
    @ViewBuilder let trailing: Trailing

    var body: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: Theme.Space.m) {
                leading
                Spacer(minLength: 0)
                trailing
            }
            VStack(alignment: .leading, spacing: Theme.Space.l) {
                leading
                trailing
            }
        }
    }
}

// MARK: - Calendar

private struct CalendarChoice: View {
    @Bindable var form: EventForm

    var body: some View {
        let calendars = form.availableCalendars
        EditorSection("Calendar") {
            if calendars.count <= Theme.Editor.mostPills {
                ChoicePills(
                    label: "Calendar", selection: $form.calendarID,
                    choices: calendars.map { .init(value: $0.id, title: $0.name, hex: $0.color) })
            } else {
                let groups = CalendarGroup.groups(of: calendars)
                ChoiceMenu(
                    "Calendar", selection: $form.calendarID,
                    current: Text(form.calendar?.name ?? ""), hex: form.calendar?.color
                ) {
                    ForEach(groups) { group in
                        Section {
                            ForEach(group.calendars, id: \.id) { calendar in
                                HStack(spacing: Theme.Space.m) {
                                    CalendarDot(hex: calendar.color)
                                    Text(calendar.name)
                                }
                                .tag(calendar.id)
                            }
                        } header: {
                            if groups.count > 1 { Text(group.title) }
                        }
                    }
                }
            }
        }
    }
}

// MARK: - The rest

enum ExtraField: CaseIterable {
    case place, guests, meeting, notes, link, zone, kind, availability, visibility

    var name: LocalizedStringKey {
        switch self {
        case .place: "Add place"
        case .guests: "Add guests"
        case .meeting: "Google Meet"
        case .notes: "Add notes"
        case .link: "Add link"
        case .zone: "Time zone"
        case .kind: "Kind"
        case .availability: "Show as free"
        case .visibility: "Visibility"
        }
    }

    var icon: DazeIcon {
        switch self {
        case .place: .pin
        case .guests: .people
        case .meeting: .video
        case .notes: .notes
        case .link: .link
        case .zone: .globe
        case .kind: .tag
        case .availability: .busy
        case .visibility: .eye
        }
    }

    /// The chips that are always on show. The others wait behind "More".
    static let common: Set<ExtraField> = [.place, .guests, .meeting, .notes]

    /// Whether the event can have this at all.
    @MainActor func isOffered(by form: EventForm) -> Bool {
        switch self {
        case .place, .notes, .link: true
        case .guests: form.showsGuests
        case .meeting: form.showsMeeting
        case .zone: !form.isAllDay
        case .kind: form.canChooseKind || form.kind != .default
        case .availability: form.showsAvailability
        case .visibility: form.showsVisibility
        }
    }

    /// Whether there is something in it already. These need no chip.
    @MainActor func isFilled(in form: EventForm) -> Bool {
        switch self {
        case .place: !form.location.isEmpty
        case .guests: !form.guests.isEmpty || !form.fixedGuests.isEmpty || form.asksAboutEmails
        case .notes: !form.notes.isEmpty
        case .link: !form.url.isEmpty
        case .zone:
            form.hasTwoZones || form.startZone != form.context.calendar.timeZone.identifier
        case .kind: form.kind != .default
        case .visibility: form.visibility != .default
        // Their chips are switches, which show it themselves.
        case .meeting, .availability: false
        }
    }
}

private struct ExtraFields: View {
    @State private var showsAll = false
    /// What had something in it when the editor opened, which stays when it is emptied.
    @State private var kept: Set<ExtraField> = []

    @Bindable var form: EventForm
    @Binding var opened: Set<ExtraField>

    var body: some View {
        let offered = ExtraField.allCases.filter { $0.isOffered(by: form) }
        let shown = offered.filter {
            opened.contains($0) || kept.contains($0) || $0.isFilled(in: form)
        }
        let chips = offered.filter { !shown.contains($0) }
        let hidden = chips.filter { !ExtraField.common.contains($0) && !isOn($0) }
        VStack(alignment: .leading, spacing: Theme.Space.l) {
            ForEach(shown, id: \.self) { field in
                ExtraRow(icon: field.icon) { content(of: field) }
            }
            if !form.attachments.isEmpty {
                ExtraRow(icon: .clip) {
                    VStack(alignment: .leading, spacing: Theme.Space.s) {
                        ForEach(form.attachments) { attachment in
                            Link(attachment.name, destination: attachment.url)
                                .help(attachment.url.absoluteString)
                        }
                    }
                    .padding(.top, 9)
                    .accessibilityElement(children: .contain)
                    .accessibilityLabel("Attachments")
                }
            }
            if !chips.isEmpty {
                WrappingLine(spacing: Theme.Control.pillSpacing) {
                    ForEach(chips.filter { showsAll || !hidden.contains($0) }, id: \.self, content: chip)
                    if !hidden.isEmpty, !showsAll {
                        Button("More", icon: .more) { showsAll = true }
                            .buttonStyle(PillStyle())
                            .accessibilityLabel("More fields")
                    }
                }
            }
            if form.showsMeeting, form.isMeetingNew {
                Text("The video link is created when you save.")
                    .font(Theme.Typeface.note)
                    .foregroundStyle(.dazeMuted)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .onAppear { kept = Set(offered.filter { $0.isFilled(in: form) }) }
    }

    private func isOn(_ field: ExtraField) -> Bool {
        switch field {
        case .meeting: form.hasMeeting
        case .availability: form.availability == .free
        default: false
        }
    }

    private func chip(_ field: ExtraField) -> some View {
        let isOn = isOn(field)
        let isSwitch = field == .meeting || field == .availability
        return Button {
            switch field {
            case .meeting: form.hasMeeting.toggle()
            case .availability: form.availability = isOn ? .busy : .free
            default: opened.insert(field)
            }
        } label: {
            Label {
                if field == .meeting, let label = form.meetingLabel {
                    Text(label)
                } else {
                    Text(field.name)
                }
            } icon: {
                Icon(field.icon, size: 16)
            }
        }
        .buttonStyle(PillStyle(isSelected: isOn))
        .accessibilityAddTraits(isSwitch ? .isToggle : [])
        .accessibilityValue(isSwitch ? (isOn ? Text("On") : Text("Off")) : Text(verbatim: ""))
    }

    @ViewBuilder private func content(of field: ExtraField) -> some View {
        let isNew = opened.contains(field)
        switch field {
        case .place:
            TextField("Place", text: $form.location, prompt: Text("Place"))
                .fieldSurface("Place")
                .focusedWhenOpened(isNew)
        case .guests: GuestFields(form: form)
        case .notes:
            TextField("Notes", text: $form.notes, prompt: Text("Notes"), axis: .vertical)
                .lineLimit(2...10)
                .fieldSurface("Notes")
                .focusedWhenOpened(isNew)
        case .link:
            VStack(alignment: .leading, spacing: Theme.Space.s) {
                TextField("Link", text: $form.url, prompt: Text(verbatim: "https://example.com"))
                    .webAddressEntry()
                    .fieldSurface("Link", isInvalid: form.problem(in: .url) != nil)
                    .focusedWhenOpened(isNew)
                if let problem = form.problem(in: .url) { ProblemText(problem) }
            }
        case .zone: zones
        case .kind: KindFields(form: form)
        case .visibility:
            ChoiceMenu(
                "Visibility", selection: $form.visibility,
                current: form.visibility == .default
                    ? Text("Default visibility") : Text(form.visibility.label)
            ) {
                ForEach(form.visibilities, id: \.self) { Text($0.label).tag($0) }
            }
        case .meeting, .availability: EmptyView()
        }
    }

    private var zones: some View {
        WrappingLine(spacing: Theme.Space.s) {
            ZoneField(
                form.hasTwoZones ? "Start time zone" : "Time zone",
                zone: form.startZone, date: form.start.gmtDate, context: form.context,
                choose: form.setStartZone)
            if form.hasTwoZones {
                Text("to", comment: "Between the time zones an event starts and ends in.")
                    .foregroundStyle(.dazeMuted)
                    .accessibilityHidden(true)
                ZoneField(
                    "End time zone", zone: form.endZone, date: form.end.gmtDate,
                    context: form.context, choose: form.setEndZone)
            }
        }
    }
}

/// A field behind its icon. The control in it has the label for VoiceOver.
private struct ExtraRow<Content: View>: View {
    let icon: DazeIcon
    @ViewBuilder let content: Content

    var body: some View {
        HStack(alignment: .top, spacing: Theme.Space.m) {
            Icon(icon)
                .foregroundStyle(.dazeMuted)
                .frame(width: 22, height: Theme.Control.fieldHeight)
            content.frame(maxWidth: .infinity, alignment: .leading)
        }
    }
}

extension View {
    /// Puts the cursor in a field that was just asked for.
    fileprivate func focusedWhenOpened(_ isNew: Bool) -> some View {
        modifier(FocusedWhenOpened(isNew: isNew))
    }
}

private struct FocusedWhenOpened: ViewModifier {
    @FocusState private var isFocused: Bool

    let isNew: Bool

    func body(content: Content) -> some View {
        content
            .focused($isFocused)
            .onAppear { if isNew { isFocused = true } }
    }
}
