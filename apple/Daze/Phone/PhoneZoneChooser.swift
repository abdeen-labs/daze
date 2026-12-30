#if os(iOS)
    import SwiftUI

    /// Every time zone in a sheet, with the phone's own and "floating" first.
    struct ZoneChooser: View {
        @Environment(\.dismiss) private var dismiss
        @State private var search = ""
        @State private var zones: [ZoneChoice] = []

        let current: String?
        let device: String
        let date: Date
        let locale: Locale
        let choose: (String?) -> Void

        var body: some View {
            let shown = ZoneChoice.matching(search, in: zones, device: device)
            NavigationStack {
                List {
                    if search.isEmpty {
                        ZoneRow(
                            title: Text("Floating"), note: Text("The same time wherever you are"),
                            isCurrent: current == nil
                        ) { choose(nil) }
                    }
                    ForEach(shown) { zone in
                        ZoneRow(
                            title: Text(zone.city), note: Text("\(zone.name), \(zone.offset)"),
                            isCurrent: zone.id == current
                        ) { choose(zone.id) }
                    }
                }
                .overlay {
                    if shown.isEmpty, !zones.isEmpty { ContentUnavailableView.search(text: search) }
                }
                .searchable(
                    text: $search, placement: .navigationBarDrawer(displayMode: .always),
                    prompt: Text("City or time zone"))
                .navigationTitle("Time Zone")
                .navigationBarTitleDisplayMode(.inline)
                .keepsBarButtons()
                .toolbar {
                    ToolbarItem(placement: .cancellationAction) {
                        Button("Cancel", role: .cancel) { dismiss() }
                    }
                }
            }
            .onAppear { zones = ZoneChoice.all(at: date, locale: locale) }
        }
    }

    private struct ZoneRow: View {
        let title: Text
        let note: Text
        let isCurrent: Bool
        let choose: () -> Void

        var body: some View {
            Button(action: choose) {
                HStack {
                    VStack(alignment: .leading) {
                        title.foregroundStyle(.primary)
                        note.font(.footnote).foregroundStyle(.secondary)
                    }
                    Spacer(minLength: 0)
                    if isCurrent {
                        Image(systemName: "checkmark").foregroundStyle(.dazeAccentInk)
                    }
                }
            }
            .buttonStyle(.plain)
            .accessibilityElement(children: .combine)
            .accessibilityAddTraits(isCurrent ? [.isButton, .isSelected] : .isButton)
        }
    }
#endif
