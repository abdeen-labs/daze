import SwiftUI

/// Time zone picker button that presents a searchable zone popover.
struct ZoneField: View {
    @State private var showsList = false

    let label: LocalizedStringKey
    /// IANA identifier, or nil for floating local time.
    let zone: String?
    /// Reference date used to compute DST-accurate GMT offsets.
    let date: Date
    let context: DateContext
    let choose: (String?) -> Void

    init(
        _ label: LocalizedStringKey, zone: String?, date: Date, context: DateContext,
        choose: @escaping (String?) -> Void
    ) {
        self.label = label
        self.zone = zone
        self.date = date
        self.context = context
        self.choose = choose
    }

    var body: some View {
        Button {
            showsList = true
        } label: {
            name
        }
        .buttonStyle(.dazeChoice)
        .accessibilityLabel(label)
        .accessibilityValue(name)
        .floating(isPresented: $showsList) {
            ZoneChooser(
                current: zone, device: context.calendar.timeZone.identifier, date: date,
                locale: context.calendar.locale ?? .current, close: { showsList = false }
            ) {
                choose($0)
                showsList = false
            }
        }
    }

    private var name: Text {
        guard let zone else { return Text("Floating") }
        guard let timeZone = TimeZone(identifier: zone) else { return Text(zone) }
        let offset = ZoneName.offset(
            timeZone, at: date, locale: context.calendar.locale ?? .current)
        return Text("\(ZoneName.city(zone)) (\(offset))", comment: "City name followed by time zone offset, e.g., “GMT-5”.")
    }
}

/// Searchable time zone list with "Floating" and the device zone first, supporting keyboard
/// navigation.
private struct ZoneChooser: View {
    @FocusState private var searchIsFocused: Bool
    @State private var search = ""
    @State private var zones: [ZoneChoice] = []
    @State private var highlighted: ZoneChoice.ID?

    let current: String?
    let device: String
    let date: Date
    let locale: Locale
    let close: () -> Void
    let choose: (String?) -> Void

    var body: some View {
        let shown = ZoneChoice.matching(search, in: zones, device: device)
        VStack(spacing: 0) {
            TextField("Search time zones", text: $search, prompt: Text("City or time zone"))
                .fieldSurface("Search time zones")
                .autocorrectionDisabled()
                .focused($searchIsFocused)
                .onSubmit { if let highlighted { choose(highlighted) } }
                .onKeyPress(keys: [.upArrow, .downArrow]) { press in
                    move(press.key == .downArrow ? 1 : -1, in: shown)
                    return .handled
                }
                .onKeyPress(.escape) {
                    close()
                    return .handled
                }
                .padding(10)
            ScrollViewReader { proxy in
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 0) {
                        if search.isEmpty {
                            ZoneRow(
                                name: Text("Floating"), note: Text("Local time in any time zone"),
                                isCurrent: current == nil, isHighlighted: false
                            ) { choose(nil) }
                        }
                        ForEach(shown) { zone in
                            ZoneRow(
                                name: Text(zone.city),
                                note: Text(verbatim: "\(zone.name), \(zone.offset)"),
                                isCurrent: zone.id == current,
                                isHighlighted: zone.id == highlighted
                            ) { choose(zone.id) }
                        }
                    }
                    .padding(.horizontal, 6)
                    .padding(.bottom, 6)
                }
                .fadesScrollEdges()
                .onChange(of: highlighted) { proxy.scrollTo(highlighted) }
            }
            .overlay {
                if shown.isEmpty, !zones.isEmpty {
                    Text("No time zones found").foregroundStyle(.dazeMuted)
                }
            }
        }
        .frame(width: 320, height: 340)
        .background(.dazeCard)
        .onAppear {
            zones = ZoneChoice.all(at: date, locale: locale)
            #if os(macOS)
                searchIsFocused = true
            #endif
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
    @State private var isHovered = false

    let name: Text
    let note: Text
    let isCurrent: Bool
    let isHighlighted: Bool
    let choose: () -> Void

    var body: some View {
        Button(action: choose) {
            HStack(spacing: Theme.Space.m) {
                VStack(alignment: .leading, spacing: 1) {
                    name.font(Theme.Typeface.strong)
                    note.font(Theme.Typeface.note).foregroundStyle(.dazeMuted)
                }
                Spacer(minLength: 0)
                if isCurrent { Icon(.check, size: 14) }
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 6)
            .background {
                if isHighlighted || isHovered {
                    RoundedRectangle(cornerRadius: Theme.Radius.menuRow).fill(.dazeHighlight)
                }
            }
            .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .onHover { isHovered = $0 }
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(isCurrent ? [.isButton, .isSelected] : .isButton)
    }
}
