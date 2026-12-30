import DazeFFI
import SwiftUI

/// The editor's fields: what and where, when, the calendar and alerts, then the rest
/// behind a disclosure.
struct EventFields: View {
    @FocusState private var titleIsFocused: Bool
    #if os(macOS)
        @State private var contentHeight: CGFloat = 420
    #endif
    @State private var showsMore: Bool
    @Environment(\.colorScheme) private var scheme
    @Environment(\.colorSchemeContrast) private var contrast

    @Bindable var form: EventForm

    init(form: EventForm) {
        self.form = form
        _showsMore = State(
            initialValue: !form.url.isEmpty || !form.notes.isEmpty
                || form.availability == .free && form.showsAvailability
                || form.visibility != .default && form.showsVisibility
                || !form.attachments.isEmpty)
    }

    var body: some View {
        rows
            .environment(\.calendar, form.context.wallClock.calendar)
            .environment(\.timeZone, .gmt)
            .environment(\.locale, form.context.calendar.locale ?? .current)
            .onChange(of: form.showsProblems) {
                if form.problem(in: .url) != nil { showsMore = true }
            }
    }

    #if os(macOS)
        private var rows: some View {
            let heights = Theme.Editor.fieldsHeight
            return ScrollView {
                VStack(alignment: .leading, spacing: Theme.Editor.rowSpacing) {
                    if let problem = form.problem(in: .form) { ProblemText(problem) }
                    HStack(spacing: Theme.Space.m) {
                        EventBar(color: calendarColor, width: Theme.Editor.titleBar)
                            .frame(
                                width: Theme.Editor.iconColumn, height: Theme.Editor.titleHeight)
                        title.font(Theme.Typeface.editorTitle)
                    }
                    .padding(.bottom, Theme.Space.s)
                    EditorRow("Location", systemImage: "mappin.and.ellipse") {
                        TextField("Location", text: $form.location, prompt: Text(verbatim: ""))
                            .fieldSurface("Location")
                    }
                    EditorGroupLine()
                    TimeFields(form: form)
                    EditorGroupLine()
                    CalendarPicker(
                        selection: $form.calendarID, calendars: form.availableCalendars)
                    KindFields(form: form)
                    AlertFields(form: form)
                    if form.showsGuests || form.showsMeeting {
                        EditorGroupLine()
                        GuestFields(form: form)
                    }
                    EditorGroupLine()
                    MoreButton(isExpanded: $showsMore)
                    if showsMore { MoreFields(form: form) }
                }
                .padding(Theme.Editor.margin)
            }
            .scrollBounceBehavior(.basedOnSize)
            .onScrollGeometryChange(for: CGFloat.self) { geometry in
                geometry.contentSize.height + geometry.contentInsets.top
                    + geometry.contentInsets.bottom
            } action: { _, height in
                contentHeight = height
            }
            // As tall as its fields, until it has to scroll. Everything grows downward, so
            // nothing the person is looking at moves.
            .frame(height: min(max(contentHeight, heights.lowerBound), heights.upperBound))
            .defaultFocus($titleIsFocused, true)
            .onAppear { titleIsFocused = true }
        }
    #else
        private var rows: some View {
            Form {
                if let problem = form.problem(in: .form) {
                    Section { ProblemText(problem) }
                }
                Section {
                    HStack(spacing: Theme.Space.m) {
                        EventBar(color: calendarColor, width: Theme.Detail.titleBar)
                        title.font(Theme.Typeface.detailTitle)
                    }
                    .fixedSize(horizontal: false, vertical: true)
                    TextField("Location", text: $form.location, prompt: Text("Location"))
                        .accessibilityLabel("Location")
                }
                Section { TimeFields(form: form) }
                Section {
                    CalendarPicker(
                        selection: $form.calendarID, calendars: form.availableCalendars)
                    KindFields(form: form)
                    AlertFields(form: form)
                }
                if form.showsGuests || form.showsMeeting {
                    Section { GuestFields(form: form) }
                }
                Section {
                    MoreButton(isExpanded: $showsMore)
                    if showsMore { MoreFields(form: form) }
                }
            }
            .scrollDismissesKeyboard(.interactively)
            // The keyboard would cover half of an existing event.
            .onAppear { titleIsFocused = form.isNew }
        }
    #endif

    private var title: some View {
        TextField("Title", text: $form.title, prompt: Text("Title"))
            .textFieldStyle(.plain)
            .focused($titleIsFocused)
            .accessibilityLabel("Title")
    }

    /// The chosen calendar's, which changes with the picker below.
    private var calendarColor: Color {
        form.availableCalendars.first { $0.id == form.calendarID }
            .map { EventPalette(hex: $0.color, scheme, contrast).mark.color } ?? .secondary
    }
}

/// A problem, under the field it is about.
struct ProblemText: View {
    let text: String

    init(_ text: String) {
        self.text = text
    }

    var body: some View {
        Label(text, systemImage: "exclamationmark.triangle.fill")
            .font(Theme.Typeface.note)
            .foregroundStyle(.red)
            .fixedSize(horizontal: false, vertical: true)
    }
}

// MARK: - Time

private struct TimeFields: View {
    let form: EventForm

    var body: some View {
        Group {
            EditorRow("All-Day", systemImage: "clock") {
                Toggle("All-Day", isOn: Binding(get: { form.isAllDay }, set: form.setAllDay))
                    .editorSwitchStyle()
            }
            if form.isAllDay {
                EditorRow("Starts") {
                    DatePicker(
                        "Starts",
                        selection: Binding {
                            form.firstDay.gmtDate
                        } set: {
                            var day = form.firstDay
                            day.gmtDate = $0
                            form.setFirstDay(day)
                        }, displayedComponents: .date)
                    .labelsHidden()
                    .fixedSize()
                }
                EditorRow("Ends") {
                    DatePicker(
                        "Ends",
                        selection: Binding {
                            form.lastDay.gmtDate
                        } set: {
                            var day = form.lastDay
                            day.gmtDate = $0
                            form.setLastDay(day)
                        }, displayedComponents: .date)
                    .labelsHidden()
                    .fixedSize()
                }
            } else {
                EditorRow("Starts") {
                    DatePicker(
                        "Starts",
                        selection: Binding {
                            form.start.gmtDate
                        } set: {
                            var time = form.start
                            time.gmtDate = $0
                            form.setStart(time)
                        }, displayedComponents: [.date, .hourAndMinute])
                    .labelsHidden()
                    .fixedSize()
                }
                EditorRow("Ends") {
                    DatePicker(
                        "Ends",
                        selection: Binding {
                            form.end.gmtDate
                        } set: {
                            var time = form.end
                            time.gmtDate = $0
                            form.setEnd(time)
                        }, displayedComponents: [.date, .hourAndMinute])
                    .labelsHidden()
                    .fixedSize()
                }
            }
            if let problem = form.problem(in: .time) { EditorNote { ProblemText(problem) } }
            if !form.isAllDay {
                ZoneField(
                    form.hasTwoZones ? "Start Time Zone" : "Time Zone", systemImage: "globe",
                    zone: form.startZone, date: form.start.gmtDate, context: form.context,
                    choose: form.setStartZone)
                if form.hasTwoZones {
                    ZoneField(
                        "End Time Zone", zone: form.endZone, date: form.end.gmtDate,
                        context: form.context, choose: form.setEndZone)
                }
            }
            RepeatFields(form: form)
        }
    }
}

// MARK: - Calendar

private struct CalendarPicker: View {
    @Environment(\.colorScheme) private var scheme
    @Environment(\.colorSchemeContrast) private var contrast

    @Binding var selection: String
    let calendars: [CalendarView]

    var body: some View {
        let groups = CalendarGroup.groups(of: calendars)
        let current = calendars.first { $0.id == selection }
        EditorChoiceRow(
            "Calendar", systemImage: "calendar", selection: $selection,
            current: Text(current?.name ?? ""),
            swatch: current.map { EventPalette(hex: $0.color, scheme, contrast).mark.color }
        ) {
            if groups.count == 1 {
                CalendarChoices(calendars: calendars)
            } else {
                ForEach(groups) { group in
                    Section(group.title) { CalendarChoices(calendars: group.calendars) }
                }
            }
        }
    }
}

private struct CalendarChoices: View {
    @Environment(\.colorScheme) private var scheme
    @Environment(\.colorSchemeContrast) private var contrast

    let calendars: [CalendarView]

    var body: some View {
        ForEach(calendars, id: \.id) { calendar in
            let color = EventPalette(hex: calendar.color, scheme, contrast).mark.color
            Label {
                Text(calendar.name)
            } icon: {
                // Menus draw symbols in one color, so the swatch is a picture.
                let mark = CGRect(
                    x: MenuPicture.sideSpace, y: 0, width: Theme.Detail.swatch,
                    height: Theme.Detail.swatch)
                Image(
                    size: CGSize(width: mark.maxX + MenuPicture.sideSpace, height: mark.height),
                    label: MenuPicture.label(calendar.name)
                ) { context in
                    context.fill(
                        Path(
                            roundedRect: mark,
                            cornerRadius: Theme.Detail.swatch * 0.3),
                        with: .color(color))
                }
            }
            .labelStyle(.titleAndIcon)
            .readsAsMenuChoice(calendar.name)
            .tag(calendar.id)
        }
    }
}

// MARK: - More

/// Opens the rest of the fields. The whole row is the button.
private struct MoreButton: View {
    @Binding var isExpanded: Bool

    var body: some View {
        Button {
            isExpanded.toggle()
        } label: {
            #if os(macOS)
                HStack(spacing: Theme.Space.m) {
                    chevron
                        .font(.system(size: 10, weight: .semibold))
                        .frame(width: Theme.Editor.iconColumn)
                    Text("More")
                    Spacer()
                }
            #else
                HStack {
                    Text("More")
                    Spacer()
                    chevron
                }
                .contentShape(.rect)
            #endif
        }
        #if os(macOS)
            .buttonStyle(.dazeQuiet)
            // The symbol stays in the column of symbols, and the fill reaches past it.
            .padding(.horizontal, -Theme.Space.l)
        #else
            .buttonStyle(.plain)
        #endif
        .accessibilityLabel("More fields")
        .accessibilityValue(isExpanded ? "Expanded" : "Collapsed")
    }

    private var chevron: some View {
        Image(systemName: "chevron.right")
            .rotationEffect(.degrees(isExpanded ? 90 : 0))
            .foregroundStyle(.secondary)
            .accessibilityHidden(true)
    }
}

private struct MoreFields: View {
    @Bindable var form: EventForm

    var body: some View {
        if form.showsAvailability {
            EditorChoiceRow(
                "Show As", systemImage: "circle.lefthalf.filled", selection: $form.availability,
                current: form.availability == .busy ? Text("Busy") : Text("Free")
            ) {
                Text("Busy").tag(AvailabilityView.busy)
                Text("Free").tag(AvailabilityView.free)
            }
        }
        if form.showsVisibility {
            EditorChoiceRow(
                "Visibility", systemImage: "eye", selection: $form.visibility,
                current: Text(form.visibility.label)
            ) {
                ForEach(form.visibilities, id: \.self) { Text($0.label).tag($0) }
            }
        }
        EditorRow("URL", systemImage: "link") {
            TextField("URL", text: $form.url, prompt: Text(verbatim: "https://example.com"))
                .webAddressEntry()
                .fieldSurface("URL")
        }
        if let problem = form.problem(in: .url) { EditorNote { ProblemText(problem) } }
        #if os(macOS)
            EditorRow("Notes", systemImage: "text.alignleft", alignment: .top) {
                TextField(
                    "Notes", text: $form.notes, prompt: Text(verbatim: ""), axis: .vertical)
                    .lineLimit(4...12)
                    .fieldSurface("Notes")
            }
        #else
            // The whole width, because a column beside its label would be too narrow.
            TextField("Notes", text: $form.notes, prompt: Text("Notes"), axis: .vertical)
                .lineLimit(4...12)
                .accessibilityLabel("Notes")
        #endif
        if !form.attachments.isEmpty {
            EditorRow("Attachments", systemImage: "paperclip", alignment: .top) {
                VStack(alignment: .leading, spacing: 0) {
                    ForEach(form.attachments) { attachment in
                        Link(attachment.name, destination: attachment.url)
                            .help(attachment.url.absoluteString)
                            .frame(minHeight: Theme.Editor.rowHeight)
                    }
                }
            }
        }
    }
}
