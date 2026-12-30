import DazeFFI
import SwiftUI

#if os(macOS)
    /// Who is invited, and the video call. Only for calendars that have them.
    struct GuestFields: View {
        @Bindable var form: EventForm

        var body: some View {
            if form.showsGuests {
                EditorRow("Guests", systemImage: "person.2", alignment: .top) {
                    VStack(alignment: .leading, spacing: Theme.Space.xs) {
                        ForEach(form.fixedGuests, id: \.email) {
                            GuestLine(guest: $0).frame(minHeight: Theme.Editor.rowHeight)
                        }
                        ForEach(form.guests) { guest in
                            GuestEditRow(form: form, guest: guest)
                        }
                        AddGuestField(form: form)
                        if let problem = form.problem(in: .guests) { ProblemText(problem) }
                    }
                }
                if form.asksAboutEmails {
                    EditorRow("Email Guests", systemImage: "envelope") {
                        Toggle("Email Guests", isOn: $form.notifiesGuests)
                            .toggleStyle(.dazeSwitch)
                            .help("Email guests about this")
                    }
                }
            }
            if form.showsMeeting {
                EditorRow("Video Call", systemImage: "video") {
                    HStack(spacing: Theme.Space.m) {
                        Toggle("Video Call", isOn: $form.hasMeeting)
                            .toggleStyle(.dazeSwitch)
                        Text(form.meetingLabel ?? String(localized: "Google Meet"))
                            .foregroundStyle(.secondary)
                    }
                }
                if form.isMeetingNew {
                    EditorNote {
                        Text("Google makes the link once the event is saved.")
                            .font(Theme.Typeface.note)
                            .foregroundStyle(.secondary)
                    }
                }
            }
        }
    }

    private struct AddGuestField: View {
        @Bindable var form: EventForm

        var body: some View {
            HStack(spacing: Theme.Space.m) {
                TextField("Add Guest", text: $form.newGuest, prompt: Text("Add a guest by email"))
                    .autocorrectionDisabled()
                    .onSubmit { form.addGuest() }
                    .fieldSurface("Add Guest")
                Button("Add") { form.addGuest() }
                    .buttonStyle(.dazeSecondary)
                    .disabled(form.newGuest.isEmpty)
            }
        }
    }

    private struct GuestEditRow: View {
        let form: EventForm
        let guest: EventForm.Guest

        var body: some View {
            let name = guest.view.displayName
            HStack(spacing: Theme.Space.m) {
                GuestLine(guest: guest.view, showsOptional: false)
                Spacer(minLength: 0)
                if !guest.view.isResource {
                    Toggle(
                        "Optional",
                        isOn: Binding(
                            get: { guest.view.isOptional },
                            set: { form.setGuest(guest.id, isOptional: $0) })
                    )
                    .toggleStyle(.checkbox)
                    .accessibilityLabel("Optional, \(name)")
                }
                Button("Remove \(name)", systemImage: "minus.circle") {
                    form.removeGuest(guest.id)
                }
                .buttonStyle(DazeButtonStyle(kind: .quiet, size: .small, isIcon: true))
                .help("Remove this guest")
            }
            .frame(minHeight: Theme.Editor.rowHeight)
        }
    }
#else
    /// Who is invited, and the video call. A guest's options are in a menu, because a line has no
    /// room for them.
    struct GuestFields: View {
        @Bindable var form: EventForm

        var body: some View {
            if form.showsGuests {
                ForEach(form.fixedGuests, id: \.email) { GuestLine(guest: $0) }
                ForEach(form.guests) { guest in
                    GuestEditRow(form: form, guest: guest)
                }
                HStack {
                    TextField(
                        "Add Guest", text: $form.newGuest, prompt: Text("Add a guest by email")
                    )
                    .labelsHidden()
                    .autocorrectionDisabled()
                    .emailEntry()
                    .accessibilityLabel("Add Guest")
                    .onSubmit { form.addGuest() }
                    Button("Add") { form.addGuest() }
                        .buttonStyle(.borderless)
                        .disabled(form.newGuest.isEmpty)
                }
                // It would start at the first words that aren't in a field: the button's.
                .alignmentGuide(.listRowSeparatorLeading) { $0[.leading] }
                if let problem = form.problem(in: .guests) { ProblemText(problem) }
                if form.asksAboutEmails {
                    Toggle("Email guests about this", isOn: $form.notifiesGuests)
                }
            }
            if form.showsMeeting {
                Toggle(isOn: $form.hasMeeting) {
                    Text(form.meetingLabel ?? String(localized: "Google Meet video call"))
                    if form.isMeetingNew { Text("Google makes the link once the event is saved.") }
                }
            }
        }
    }

    private struct GuestEditRow: View {
        let form: EventForm
        let guest: EventForm.Guest

        var body: some View {
            HStack(spacing: Theme.Space.m) {
                GuestLine(guest: guest.view)
                Spacer(minLength: 0)
                Menu {
                    optional
                    Button("Remove", systemImage: "trash", role: .destructive) {
                        form.removeGuest(guest.id)
                    }
                } label: {
                    Label("Options for \(guest.view.displayName)", systemImage: "ellipsis")
                        .labelStyle(.iconOnly)
                        .frame(minWidth: 30, minHeight: 30)
                        .contentShape(.rect)
                }
            }
        }

        @ViewBuilder private var optional: some View {
            if !guest.view.isResource {
                Toggle(
                    "Optional",
                    isOn: Binding(
                        get: { guest.view.isOptional },
                        set: { form.setGuest(guest.id, isOptional: $0) }))
            }
        }
    }
#endif

/// What kind of event it is, and the settings that go with the kind.
struct KindFields: View {
    @Bindable var form: EventForm

    var body: some View {
        if form.canChooseKind {
            EditorChoiceRow(
                "Kind", systemImage: "tag", selection: $form.kind, current: Text(form.kind.label)
            ) {
                ForEach(EventTypeView.creatable, id: \.self) { Text($0.label).tag($0) }
            }
        } else if form.kind != .default {
            EditorRow("Kind", systemImage: "tag") {
                Text(form.kind.label)
                    #if os(macOS)
                        // In line with the menus around it.
                        .padding(.leading, Theme.Space.m)
                    #endif
                    .accessibilityLabel("Kind: \(Text(form.kind.label))")
            }
        }
        switch form.kind {
        case .focusTime, .outOfOffice:
            EditorChoiceRow(
                "Invitations", selection: $form.kindSettings.decline,
                current: Text(form.kindSettings.decline.label)
            ) {
                ForEach(AutoDeclineView.all, id: \.self) { Text($0.label).tag($0) }
            }
            if form.kindSettings.decline != .nothing {
                EditorRow("Message") {
                    TextField(
                        "Message", text: $form.kindSettings.message,
                        prompt: Text("Sent when declining")
                    )
                    .fieldSurface("Message")
                }
            }
            if form.kind == .focusTime {
                EditorRow("Do Not Disturb") {
                    HStack(spacing: Theme.Space.m) {
                        Toggle(
                            "Do Not Disturb in Google Chat",
                            isOn: $form.kindSettings.doNotDisturb
                        )
                        .editorSwitchStyle()
                        Text("In Google Chat")
                            .foregroundStyle(.secondary)
                            .accessibilityHidden(true)
                    }
                }
            }
        case .workingLocation:
            EditorChoiceRow(
                "Place", selection: $form.kindSettings.place,
                current: name(of: form.kindSettings.place)
            ) {
                ForEach([KindSettings.Place.home, .office, .custom], id: \.self) {
                    name(of: $0).tag($0)
                }
            }
            if form.kindSettings.place != .home {
                EditorRow("Name") {
                    TextField(
                        "Name", text: $form.kindSettings.placeName, prompt: Text(verbatim: "")
                    )
                    .fieldSurface("Name")
                }
            }
        case .default, .birthday, .fromGmail: EmptyView()
        }
    }

    private func name(of place: KindSettings.Place) -> Text {
        switch place {
        case .home: Text("Home")
        case .office: Text("Office")
        case .custom: Text("Another place")
        }
    }
}
