import SwiftUI

/// A time zone as a button with its city, which opens a searchable list.
struct ZoneField: View {
    @State private var showsList = false

    let label: LocalizedStringKey
    let systemImage: String?
    /// Nil is a floating time.
    let zone: String?
    /// Zones' offsets are shown as they are on this date.
    let date: Date
    let context: DateContext
    let choose: (String?) -> Void

    init(
        _ label: LocalizedStringKey, systemImage: String? = nil, zone: String?, date: Date,
        context: DateContext,
        choose: @escaping (String?) -> Void
    ) {
        self.label = label
        self.systemImage = systemImage
        self.zone = zone
        self.date = date
        self.context = context
        self.choose = choose
    }

    #if os(macOS)
        var body: some View {
            EditorRow(label, systemImage: systemImage) {
                Button {
                    showsList = true
                } label: {
                    name
                }
                .buttonStyle(.dazeChoice)
                .accessibilityLabel(label)
                .accessibilityValue(name)
                .popover(isPresented: $showsList, arrowEdge: .trailing) { list }
            }
        }
    #else
        /// The whole row is the button.
        var body: some View {
            Button {
                showsList = true
            } label: {
                LabeledContent {
                    HStack(spacing: Theme.Space.xs) {
                        name
                        Image(systemName: "chevron.up.chevron.down")
                            .imageScale(.small)
                            .accessibilityHidden(true)
                    }
                    .foregroundStyle(.tint)
                } label: {
                    Text(label).foregroundStyle(Color.primary)
                }
            }
            .sheet(isPresented: $showsList) { list }
        }
    #endif

    private var list: some View {
        ZoneChooser(
            current: zone, device: context.calendar.timeZone.identifier, date: date,
            locale: context.calendar.locale ?? .current
        ) {
            choose($0)
            showsList = false
        }
    }

    private var name: Text {
        guard let zone else { return Text("Floating") }
        guard let timeZone = TimeZone(identifier: zone) else { return Text(zone) }
        let offset = ZoneName.offset(
            timeZone, at: date, locale: context.calendar.locale ?? .current)
        return Text("\(ZoneName.city(zone)) (\(offset))", comment: "A city, then its time zone’s offset, such as “GMT-5”.")
    }
}

#if os(macOS)
    /// Every time zone, with the device's own and "floating" first. Typing narrows the list,
    /// the arrow keys move through it and Return chooses.
    struct ZoneChooser: View {
        @FocusState private var searchIsFocused: Bool
        @State private var search = ""
        @State private var zones: [ZoneChoice] = []
        @State private var highlighted: ZoneChoice.ID?

        let current: String?
        let device: String
        let date: Date
        let locale: Locale
        let choose: (String?) -> Void

        var body: some View {
            let shown = ZoneChoice.matching(search, in: zones, device: device)
            VStack(spacing: 0) {
                TextField("Search Time Zones", text: $search, prompt: Text("City or time zone"))
                    .fieldSurface("Search Time Zones")
                    .focused($searchIsFocused)
                    .onSubmit { if let highlighted { choose(highlighted) } }
                    .onKeyPress(keys: [.upArrow, .downArrow]) { press in
                        move(press.key == .downArrow ? 1 : -1, in: shown)
                        return .handled
                    }
                    .padding(10)
                Rectangle().fill(.gridRow).frame(height: Theme.Space.hairline)
                ScrollViewReader { proxy in
                    ScrollView {
                        LazyVStack(alignment: .leading, spacing: 0) {
                            if search.isEmpty { FloatingRow(isCurrent: current == nil) { choose(nil) } }
                            ForEach(shown) { zone in
                                ZoneRow(
                                    zone: zone, isCurrent: zone.id == current,
                                    isHighlighted: zone.id == highlighted
                                ) { choose(zone.id) }
                            }
                        }
                        .padding(6)
                    }
                    .onChange(of: highlighted) { proxy.scrollTo(highlighted) }
                }
                .overlay {
                    if shown.isEmpty, !zones.isEmpty { ContentUnavailableView.search(text: search) }
                }
            }
            .frame(width: 320, height: 340)
            .onAppear {
                zones = ZoneChoice.all(at: date, locale: locale)
                searchIsFocused = true
            }
            .onChange(of: search) {
                highlighted =
                    search.isEmpty
                    ? nil : ZoneChoice.matching(search, in: zones, device: device).first?.id
            }
        }

        private func move(_ step: Int, in shown: [ZoneChoice]) {
            guard !shown.isEmpty else { return }
            let index = shown.firstIndex { $0.id == highlighted }
            let next = index.map { $0 + step } ?? (step > 0 ? 0 : shown.count - 1)
            highlighted = shown[min(max(next, 0), shown.count - 1)].id
        }
    }

    private struct ZoneRow: View {
        let zone: ZoneChoice
        let isCurrent: Bool
        let isHighlighted: Bool
        let choose: () -> Void

        var body: some View {
            ListRow(isCurrent: isCurrent, isHighlighted: isHighlighted, choose: choose) {
                VStack(alignment: .leading, spacing: 0) {
                    Text(zone.city)
                    Text(zone.name).font(.caption).opacity(0.7)
                }
                Spacer()
                Text(zone.offset).font(.callout).monospacedDigit().opacity(0.7)
            }
        }
    }

    private struct FloatingRow: View {
        let isCurrent: Bool
        let choose: () -> Void

        var body: some View {
            ListRow(isCurrent: isCurrent, isHighlighted: false, choose: choose) {
                VStack(alignment: .leading, spacing: 0) {
                    Text("Floating")
                    Text("The same time wherever you are").font(.caption).opacity(0.7)
                }
                Spacer()
            }
        }
    }

    private struct ListRow<Content: View>: View {
        @State private var isHovered = false

        let isCurrent: Bool
        let isHighlighted: Bool
        let choose: () -> Void
        @ViewBuilder let content: Content

        var body: some View {
            Button(action: choose) {
                HStack(spacing: 6) {
                    Image(systemName: "checkmark")
                        .imageScale(.small)
                        .opacity(isCurrent ? 1 : 0)
                        .accessibilityHidden(true)
                    content
                }
                .padding(.horizontal, 6)
                .padding(.vertical, 4)
                .contentShape(.rect)
            }
            .buttonStyle(.plain)
            .background(
                ControlFill(
                    isVisibleAtRest: false,
                    state: ControlState(isHovered: isHovered, isSelected: isHighlighted)),
                in: .rect(cornerRadius: Theme.Radius.control))
            .onHover { isHovered = $0 }
            .accessibilityElement(children: .combine)
            .accessibilityAddTraits(isCurrent ? [.isButton, .isSelected] : .isButton)
        }
    }
#endif
