#if os(macOS)
    import DazeFFI
    import SwiftUI

    /// The calendars page: the list on the left and the selected calendar on the right.
    struct CalendarSettingsView: View {
        @Environment(AppModel.self) private var model
        @State private var list: CalendarListModel?
        @State private var pendingDelete: CalendarView?
        /// Comes back when this page is shown again without a particular calendar.
        @State private var lastSelection: String?

        let commands: SettingsCommands

        var body: some View {
            HStack(spacing: 0) {
                if let list {
                    VStack(spacing: 0) {
                        CalendarList(
                            groups: list.groups(of: model.calendars),
                            selection: Binding(get: { selected?.id }, set: select)
                        ) { group in
                            Task { await list.reorder(group) }
                        }
                        if ![.connected, .unavailable].contains(model.iCloud.state) {
                            Divider()
                            ICloudStatusView(connection: model.iCloud)
                                .formButtonStyle(small: true)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .padding(Theme.Space.m)
                        }
                        Divider()
                        CalendarListBar(
                            canDelete: selected.map { removal(of: $0) != nil } ?? false,
                            move: move(by:),
                            add: { model.settingsDestination = .addCalendar },
                            delete: { pendingDelete = selected })
                    }
                    .frame(width: 220)
                    .background(.background)
                }
                Divider()
                if let selected {
                    CalendarDetailView(calendar: selected, commands: commands) {
                        pendingDelete = selected
                    }
                    // Each calendar gets its own state, so nothing typed for one can reach
                    // another.
                    .id(selected.id)
                } else {
                    NoCalendarsView(
                        iCloud: model.iCloud,
                        add: { model.settingsDestination = .addCalendar })
                }
            }
            .onChange(of: model.calendars.map(\.id), initial: true) { _, ids in
                if let list {
                    list.order.receive(ids)
                } else {
                    list = CalendarListModel(calendars: model.calendars, commands: commands)
                }
            }
            .onChange(of: selected?.id, initial: true) { _, id in lastSelection = id }
            .sheet(isPresented: isAdding) {
                AddCalendarSheet(
                    model: AddCalendarModel(
                        engine: model.engine, usedColors: model.calendars.map(\.color),
                        offersICloud: model.iCloud.state == .connected),
                    onFinish: { id in select(id ?? lastSelection) })
            }
            .confirmationDialog(
                pendingDelete.map { DeleteWording.title(for: $0, removal: removal(of: $0)) } ?? "", item: $pendingDelete
            ) { calendar in
                Button(DeleteWording.button(removal: removal(of: calendar)), role: .destructive) {
                    Task { await list?.delete(calendar) }
                }
            } message: { calendar in
                Text(DeleteWording.message(for: calendar, removal: removal(of: calendar)))
            }
        }

        private func removal(of calendar: CalendarView) -> CalendarRights.Removal? {
            model.google.rights(to: calendar).removal
        }

        /// The calendar the destination names, or else the last one shown, or the first.
        private var selected: CalendarView? {
            if case .calendars(let id?) = model.settingsDestination,
                let calendar = model.calendar(id: id)
            {
                return calendar
            }
            return lastSelection.flatMap(model.calendar) ?? list?.groups(of: model.calendars).first?.calendars.first
        }

        private var isAdding: Binding<Bool> {
            Binding {
                model.settingsDestination == .addCalendar
            } set: { isAdding in
                if !isAdding, model.settingsDestination == .addCalendar { select(lastSelection) }
            }
        }

        private func select(_ id: String?) {
            model.settingsDestination = .calendars(id: id)
        }

        /// Moves the selected calendar within its group. Nil when it can't go further.
        private func move(by offset: Int) -> (() -> Void)? {
            guard let list, let id = selected?.id,
                let group = list.groups(of: model.calendars).first(where: {
                    $0.calendars.contains { $0.id == id }
                }),
                let order = ListOrder.moving(id, by: offset, in: group.calendars.map(\.id))
            else { return nil }
            return { Task { await list.reorder(order) } }
        }
    }

    private struct CalendarList: View {
        @Environment(AppModel.self) private var model

        let groups: [CalendarGroup]
        @Binding var selection: String?
        /// Gets one group's IDs in their new order. Calendars stay in their own group.
        let reorder: ([String]) -> Void

        var body: some View {
            List(selection: $selection) {
                ForEach(groups) { group in
                    Section(group.title) {
                        ForEach(group.calendars, id: \.id) { calendar in
                            CalendarListRow(
                                name: calendar.name, color: calendar.color,
                                hasProblem: calendar.link?.lastError != nil
                                    || model.google.status(ofCalendar: calendar.id)?.lastError != nil)
                                .listRowSeparator(.hidden)
                        }
                        .onMove { source, destination in
                            var ids = group.calendars.map(\.id)
                            ids.move(fromOffsets: source, toOffset: destination)
                            reorder(ids)
                        }
                    }
                    .listSectionSeparator(.hidden)
                }
            }
            .listStyle(.inset)
            .accessibilityLabel("Calendars")
        }
    }

    private struct CalendarListRow: View {
        @Environment(\.colorScheme) private var colorScheme
        @Environment(\.colorSchemeContrast) private var contrast

        let name: String
        let color: String
        let hasProblem: Bool

        var body: some View {
            HStack(spacing: 7) {
                Circle()
                    .fill(EventPalette(hex: color, colorScheme, contrast).mark.color)
                    .frame(width: 10, height: 10)
                    .accessibilityHidden(true)
                Text(name)
                    .lineLimit(1)
                    .truncationMode(.tail)
                Spacer(minLength: 0)
                if hasProblem {
                    Image(systemName: "exclamationmark.triangle.fill")
                        .foregroundStyle(.yellow)
                        .help("This calendar couldn’t be refreshed")
                        .accessibilityLabel("Couldn’t be refreshed")
                }
            }
        }
    }

    private struct CalendarListBar: View {
        let canDelete: Bool
        let move: (_ offset: Int) -> (() -> Void)?
        let add: () -> Void
        let delete: () -> Void

        var body: some View {
            let (up, down) = (move(-1), move(1))
            HStack(spacing: 2) {
                Button("Add Calendar…", systemImage: "plus", action: add)
                    .help("Add a calendar")
                Button("Delete…", systemImage: "minus", action: delete)
                    .help("Delete the selected calendar")
                    .disabled(!canDelete)
                Spacer()
                Button("Move Up", systemImage: "chevron.up") { up?() }
                    .help("Move the selected calendar up")
                    .disabled(up == nil)
                Button("Move Down", systemImage: "chevron.down") { down?() }
                    .help("Move the selected calendar down")
                    .disabled(down == nil)
            }
            .labelStyle(.iconOnly)
            .buttonStyle(.accessoryBar)
            .padding(6)
        }
    }

    private struct NoCalendarsView: View {
        let iCloud: ICloudConnection
        let add: () -> Void

        var body: some View {
            ContentUnavailableView {
                Label("No Calendars", systemImage: "calendar")
            } description: {
                Text("Create a calendar on this Mac, or subscribe to one with its link.")
            } actions: {
                Button("Add Calendar…", action: add).formButtonStyle()
                ICloudStatusView(connection: iCloud).formButtonStyle()
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }
#endif
