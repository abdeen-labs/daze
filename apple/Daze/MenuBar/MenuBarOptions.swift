#if os(macOS)
    import Foundation
    import Observation

    /// Everything the user can choose about the menu bar item and its panel.
    nonisolated struct MenuBarOptions: Equatable, Sendable {
        /// What the item shows besides the next event.
        enum Look: String, CaseIterable, Sendable {
            case iconAndDay, icon, day, date

            var showsIcon: Bool { self == .iconAndDay || self == .icon }

            var name: LocalizedStringResource {
                switch self {
                case .iconAndDay: "Icon and day"
                case .icon:
                    LocalizedStringResource("Icon", comment: "What the menu bar item shows.")
                case .day:
                    LocalizedStringResource("Day", comment: "What the menu bar item shows: 30")
                case .date:
                    LocalizedStringResource("Date", comment: "What the menu bar item shows: Wed 30")
                }
            }
        }

        /// How long before its start an event appears in the menu bar.
        enum Lead: Int, CaseIterable, Sendable {
            case quarterHour = 15
            case halfHour = 30
            case hour = 60
            case threeHours = 180
            /// Any time on the day of the event.
            case today = 0
        }

        var isShown = true
        var look = Look.iconAndDay
        var showsNextEvent = false
        var lead = Lead.halfHour
        /// The most characters of a title the item shows, so it can't crowd out other items.
        var titleLimit = 20
        var hidesTitles = false
        var showsCallIcon = true
        /// How many days the panel lists, starting today.
        var days = 2
        /// Calendars left out of the panel and the item. Kept as exclusions so that a calendar
        /// added later shows up.
        var hiddenCalendars: Set<String> = []
        /// Whether the panel lists reminders that are overdue or due today.
        var showsReminders = true

        static let titleLimits = [10, 20, 30, 40]
        static let dayCounts = [1, 2, 3, 7]
    }

    /// The menu bar options, saved on this Mac.
    @Observable
    final class MenuBarSettings {
        var options: MenuBarOptions {
            // SwiftUI often writes the value it just read back through `isInserted`.
            didSet { if options != oldValue { save() } }
        }

        @ObservationIgnored private let defaults: UserDefaults

        init(defaults: UserDefaults = .standard) {
            self.defaults = defaults
            var options = MenuBarOptions()
            func read<Value>(_ key: String, _ value: (String) -> Value?, into target: inout Value) {
                guard defaults.object(forKey: key) != nil, let value = value(key) else { return }
                target = value
            }
            read(Key.isShown, defaults.bool, into: &options.isShown)
            read(
                Key.look, { defaults.string(forKey: $0).flatMap(MenuBarOptions.Look.init) },
                into: &options.look)
            read(Key.showsNextEvent, defaults.bool, into: &options.showsNextEvent)
            read(
                Key.lead, { MenuBarOptions.Lead(rawValue: defaults.integer(forKey: $0)) },
                into: &options.lead)
            read(
                Key.titleLimit,
                { Self.known(defaults.integer(forKey: $0), MenuBarOptions.titleLimits) },
                into: &options.titleLimit)
            read(Key.hidesTitles, defaults.bool, into: &options.hidesTitles)
            read(Key.showsCallIcon, defaults.bool, into: &options.showsCallIcon)
            read(
                Key.days, { Self.known(defaults.integer(forKey: $0), MenuBarOptions.dayCounts) },
                into: &options.days)
            read(
                Key.hiddenCalendars, { defaults.stringArray(forKey: $0).map(Set.init) },
                into: &options.hiddenCalendars)
            read(Key.showsReminders, defaults.bool, into: &options.showsReminders)
            self.options = options
        }

        private static func known(_ value: Int, _ choices: [Int]) -> Int? {
            choices.contains(value) ? value : nil
        }

        private func save() {
            defaults.set(options.isShown, forKey: Key.isShown)
            defaults.set(options.look.rawValue, forKey: Key.look)
            defaults.set(options.showsNextEvent, forKey: Key.showsNextEvent)
            defaults.set(options.lead.rawValue, forKey: Key.lead)
            defaults.set(options.titleLimit, forKey: Key.titleLimit)
            defaults.set(options.hidesTitles, forKey: Key.hidesTitles)
            defaults.set(options.showsCallIcon, forKey: Key.showsCallIcon)
            defaults.set(options.days, forKey: Key.days)
            defaults.set(options.hiddenCalendars.sorted(), forKey: Key.hiddenCalendars)
            defaults.set(options.showsReminders, forKey: Key.showsReminders)
        }

        private enum Key {
            static let isShown = "MenuBarShown"
            static let look = "MenuBarLook"
            static let showsNextEvent = "MenuBarNextEvent"
            static let lead = "MenuBarLead"
            static let titleLimit = "MenuBarTitleLimit"
            static let hidesTitles = "MenuBarHidesTitles"
            static let showsCallIcon = "MenuBarCallIcon"
            static let days = "MenuBarDays"
            static let hiddenCalendars = "MenuBarHiddenCalendars"
            static let showsReminders = "MenuBarReminders"
        }
    }
#endif
