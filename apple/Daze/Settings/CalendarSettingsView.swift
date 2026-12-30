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
            HStack(alignment: .top, spacing: 0) {
                if let selected {
                    if let list { sideList(list) }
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
            .question(
                { Text(DeleteWording.title(for: $0, removal: removal(of: $0))) },
                presenting: $pendingDelete
            ) { calendar in
                CommandButton(DeleteWording.button(removal: removal(of: calendar)), role: .destructive) {
                    Task { await list?.delete(calendar) }
                }
                CommandButton("Cancel", role: .cancel) {}
            } message: { calendar in
                Text(DeleteWording.message(for: calendar, removal: removal(of: calendar)))
            }
        }

        private func sideList(_ list: CalendarListModel) -> some View {
            VStack(alignment: .leading, spacing: 0) {
                CalendarSideList(
                    groups: list.groups(of: model.calendars),
                    selection: Binding(get: { selected?.id }, set: select),
                    move: { id, offset in move(id, by: offset) }
                ) { group in
                    Task { await list.reorder(group) }
                }
                VStack(alignment: .leading, spacing: Theme.Space.m) {
                    if ![.connected, .unavailable].contains(model.iCloud.state) {
                        ICloudStatusView(connection: model.iCloud)
                            .buttonStyle(.dazeSmall)
                            .font(Theme.Typeface.note)
                    }
                    Button("Add calendar", icon: .plus) {
                        model.settingsDestination = .addCalendar
                    }
                    .buttonStyle(.dazeSecondary)
                }
                .padding(.horizontal, Theme.Space.xl)
                .padding(.vertical, Theme.Space.l)
            }
            .frame(width: SideList<String, EmptyView>.width)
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
            return lastSelection.flatMap(model.calendar)
                ?? list?.groups(of: model.calendars).first?.calendars.first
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

        /// Moves a calendar within its group. Nil when it can't go further.
        private func move(_ id: String, by offset: Int) -> (() -> Void)? {
            guard let list,
                let group = list.groups(of: model.calendars).first(where: {
                    $0.calendars.contains { $0.id == id }
                }),
                let order = ListOrder.moving(id, by: offset, in: group.calendars.map(\.id))
            else { return nil }
            return { Task { await list.reorder(order) } }
        }
    }

    private struct CalendarSideList: View {
        @Environment(AppModel.self) private var model

        let groups: [CalendarGroup]
        @Binding var selection: String?
        let move: (_ id: String, _ offset: Int) -> (() -> Void)?
        /// Gets one group's IDs in their new order. Calendars stay in their own group.
        let reorder: ([String]) -> Void

        var body: some View {
            SideList(
                label: "Calendars", selection: $selection,
                values: groups.flatMap { $0.calendars.map(\.id) }
            ) {
                ForEach(groups) { group in
                    SideHeading(title: group.title)
                    VStack(spacing: 1) {
                        ForEach(group.calendars, id: \.id) { row($0) }
                            .reorderable()
                    }
                    .reorderContainer(for: CalendarView.self, itemID: \.id) { difference in
                        reorder(
                            ListOrder.moving(
                                difference.sources, before: difference.next,
                                in: group.calendars.map(\.id)))
                    }
                }
            }
        }

        private func row(_ calendar: CalendarView) -> some View {
            let isSelected = calendar.id == selection
            let hasProblem =
                calendar.link?.lastError != nil
                || model.google.status(ofCalendar: calendar.id)?.lastError != nil
            return Button {
                selection = calendar.id
            } label: {
                HStack(spacing: 9) {
                    CalendarDot(hex: calendar.color, isHollow: !calendar.visible)
                    Text(calendar.name).lineLimit(1).truncationMode(.tail)
                    Spacer(minLength: 0)
                    if hasProblem {
                        Icon(.warning, size: 15)
                            .foregroundStyle(.dazeDanger)
                            .help("This calendar couldn’t be refreshed")
                            .accessibilityHidden(false)
                            .accessibilityLabel("Couldn’t be refreshed")
                    }
                }
            }
            .buttonStyle(SideRowStyle(isSelected: isSelected))
            .accessibilityAddTraits(isSelected ? .isSelected : [])
            .contextMenu {
                let (up, down) = (move(calendar.id, -1), move(calendar.id, 1))
                Button("Move up") { up?() }.disabled(up == nil)
                Button("Move down") { down?() }.disabled(down == nil)
            }
        }
    }

    private struct NoCalendarsView: View {
        let iCloud: ICloudConnection
        let add: () -> Void

        var body: some View {
            EmptyPage(
                "No calendars", icon: .calendar,
                message: Text("Create a local calendar or subscribe to a URL.")
            ) {
                Button("Add calendar", action: add).buttonStyle(.dazePrimary)
                ICloudStatusView(connection: iCloud).buttonStyle(.dazeSecondary)
            }
        }
    }
#endif
