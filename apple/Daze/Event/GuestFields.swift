import DazeFFI
import SwiftUI

/// Editor controls for viewing, adding, and managing event attendees.
struct GuestFields: View {
    @Bindable var form: EventForm

    var body: some View {
        VStack(alignment: .leading, spacing: Theme.Space.s) {
            ForEach(form.fixedGuests, id: \.email) { guest in
                GuestLine(guest: guest).frame(minHeight: Theme.Control.fieldHeight)
            }
            ForEach(form.guests) { guest in
                GuestEditRow(form: form, guest: guest)
            }
            VStack(alignment: .leading, spacing: Theme.Space.s) {
                HStack(spacing: Theme.Space.s) {
                    TextField("Add guest", text: $form.newGuest, prompt: Text("Add a guest by email"))
                        .autocorrectionDisabled()
                        .emailEntry()
                        .onSubmit { addGuest() }
                        .fieldSurface("Add guest", isInvalid: form.problem(in: .guests) != nil)
                    if !form.newGuest.isEmpty {
                        Button("Add") { addGuest() }.buttonStyle(.dazeSecondary)
                    }
                }
                if let problem = form.problem(in: .guests) { ProblemText(problem) }
            }
            .showsProblem(of: EventForm.Field.guests)
            if form.asksAboutEmails {
                Toggle("Email guests", isOn: $form.notifiesGuests)
                    .toggleStyle(.dazeCheck)
                    .padding(.vertical, Theme.Space.xs)
            }
        }
    }

    private func addGuest() { Theme.Motion.run { _ = form.addGuest() } }
}

private struct GuestEditRow: View {
    let form: EventForm
    let guest: EventForm.Guest

    var body: some View {
        let name = guest.view.displayName
        HStack(spacing: Theme.Space.s) {
            GuestLine(guest: guest.view)
            ActionMenu(style: DazeButtonStyle(kind: .quiet, size: .small, isIcon: true)) {
                Label("Options for \(name)", icon: .more)
            } rows: {
                if !guest.view.isResource {
                    let isOptional = guest.view.isOptional
                    CommandButton(isOptional ? "Make required" : "Make optional", icon: .person) {
                        form.setGuest(guest.id, isOptional: !isOptional)
                    }
                }
                CommandButton("Remove", icon: .trash, role: .destructive) {
                    Theme.Motion.run { form.removeGuest(guest.id) }
                }
            }
        }
        .frame(minHeight: Theme.Control.fieldHeight)
    }
}

/// Editor controls for Google event type and type-specific settings.
struct KindFields: View {
    @Bindable var form: EventForm

    var body: some View {
        VStack(alignment: .leading, spacing: Theme.Space.s) {
            if form.canChooseKind {
                ChoiceMenu("Kind", selection: $form.kind, current: Text(form.kind.label)) {
                    ForEach(EventTypeView.creatable, id: \.self) { Text($0.label).tag($0) }
                }
            } else {
                Text(form.kind.label)
                    .frame(minHeight: Theme.Control.fieldHeight)
                    .accessibilityLabel("Kind: \(Text(form.kind.label))")
            }
            switch form.kind {
            case .focusTime, .outOfOffice: declining
            case .workingLocation: place
            case .default, .birthday, .fromGmail: EmptyView()
            }
        }
    }

    @ViewBuilder private var declining: some View {
        ChoiceMenu(
            "Invitations", selection: $form.kindSettings.decline,
            current: Text(form.kindSettings.decline.label)
        ) {
            ForEach(AutoDeclineView.all, id: \.self) { Text($0.label).tag($0) }
        }
        if form.kindSettings.decline != .nothing {
            TextField(
                "Message", text: $form.kindSettings.message,
                prompt: Text("Message sent when declining")
            )
            .fieldSurface("Message")
        }
        if form.kind == .focusTime {
            Toggle(
                "Do not disturb in Google Chat", isOn: $form.kindSettings.doNotDisturb
            )
            .toggleStyle(.dazeCheck)
            .padding(.vertical, Theme.Space.xs)
        }
    }

    @ViewBuilder private var place: some View {
        ChoiceMenu(
            "Working from", selection: $form.kindSettings.place,
            current: name(of: form.kindSettings.place)
        ) {
            ForEach([KindSettings.Place.home, .office, .custom], id: \.self) {
                name(of: $0).tag($0)
            }
        }
        if form.kindSettings.place != .home {
            TextField("Name", text: $form.kindSettings.placeName, prompt: Text("Location name"))
                .fieldSurface("Name")
        }
    }

    private func name(of place: KindSettings.Place) -> Text {
        switch place {
        case .home: Text("Home")
        case .office: Text("Office")
        case .custom: Text("Other")
        }
    }
}
