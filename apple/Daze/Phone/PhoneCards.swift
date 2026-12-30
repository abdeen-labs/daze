#if os(iOS)
    import DazeFFI
    import SwiftUI

    /// iOS bottom sheet displaying `EventCard`.
    struct PhoneEventCard: View {
        @Environment(PhoneCalendar.self) private var phone
        @Environment(\.colorScheme) private var colorScheme
        @Environment(\.colorSchemeContrast) private var contrast
        /// Retains the last occurrence during sheet dismissal animation.
        @State private var last: OccurrenceView?

        var body: some View {
            if let occurrence = phone.openEvent ?? last {
                let palette = EventPalette(hex: occurrence.color, colorScheme, contrast)
                EventCard(occurrence: occurrence)
                    .fitsSheet()
                    .floatingHost()
                    .presentationBackground(palette.fill.color)
                    .onChange(of: phone.openEvent, initial: true) { _, open in
                        if let open { last = open }
                    }
            }
        }
    }

    /// iOS bottom sheet with calendar visibility pills, sync alerts, and settings shortcuts.
    struct PhoneCalendarsCard: View {
        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone

        var body: some View {
            VStack(alignment: .leading, spacing: 0) {
                PhoneTitle(title: "Calendars", close: { phone.sheet = nil })
                VStack(alignment: .leading, spacing: 20) {
                    ForEach(model.sync.state.attention, id: \.self) { attention in
                        Button { phone.openSettings(.sync) } label: {
                            HStack(alignment: .firstTextBaseline, spacing: Theme.Space.s) {
                                Icon(.alert, size: 16)
                                Text(SyncAttentionNotice(attention).title)
                                    .multilineTextAlignment(.leading)
                            }
                            .font(Theme.Typeface.strong)
                            .foregroundStyle(.dazeDanger)
                            .contentShape(.rect)
                        }
                        .buttonStyle(.plain)
                        .accessibilityHint("Opens sync settings")
                    }
                    CalendarPills { phone.openSettings($0) }
                    ICloudStatusView(connection: model.iCloud).buttonStyle(.dazeSecondary)
                    WrappingLine(spacing: Theme.Space.m) {
                        Button("Add calendar", icon: .plus) { phone.openSettings(.addCalendar) }
                        Button("Settings", icon: .settings) { phone.openSettings() }
                    }
                    .buttonStyle(.dazeSecondary)
                }
                .padding(.horizontal, Theme.Phone.margin)
                .padding(.top, Theme.Space.l)
                .padding(.bottom, Theme.Space.s)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .fitsSheet()
            .floatingHost()
            .presentationBackground(.dazeCard)
        }
    }

    /// Full-height search sheet keeping results visible above the software keyboard.
    struct PhoneSearch: View {
        var body: some View {
            EventSearch()
                .frame(maxHeight: .infinity, alignment: .top)
                .floatingHost()
                .presentationBackground(.dazeCard)
        }
    }
#endif
