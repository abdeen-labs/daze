#if DEBUG
    import DazeFFI
    import SwiftUI

    // Fictional people, places, and plans.

    nonisolated extension SampleEngine.State {
        /// Fills the three months around `today`, with the busiest days near it.
        mutating func fill(today: Day) {
            calendars = [
                .sample(id: "work", source: .local, name: "Work", color: "#1A73E8"),
                .sample(id: "home", source: .local, name: "Home", color: "#33B679"),
                .sample(id: "family", source: .local, name: "Family", color: "#F6BF26"),
                .sample(id: "training", source: .local, name: "Training", color: "#D50000"),
                .sample(
                    id: "holidays", source: .link, name: "US Holidays", color: "#8E24AA",
                    link: LinkStatus(
                        displayUrl: "https://holidays.example.com",
                        lastFetchedMs: Date.now.ms - 1_200_000, lastError: nil)),
                .sample(
                    id: "league", source: .link, name: "Riverside Soccer League", color: "#F4511E",
                    link: LinkStatus(
                        displayUrl: "https://league.example.com",
                        lastFetchedMs: Date.now.ms - 90_000_000,
                        lastError: "The calendar server timed out.")),
            ]
            alertSettings.rules = [
                AlertRuleView(
                    id: "rule-travel", name: "With location", enabled: true, calendarIds: nil,
                    conditions: [.hasLocation(value: true)], action: .add,
                    alerts: [.before(minutes: 120)])
            ]

            let monday = today - (today.weekday + 5) % 7
            addSeries(from: monday - 28)
            addThisWeek(today: today, monday: monday)
            for month in -1...1 {
                addMonth(today.firstOfMonth.adding(months: month))
            }
            for index in events.indices where events[index].id.isEmpty {
                events[index].id = "sample-\(index)"
            }
        }

        private mutating func timed(
            _ calendar: String, _ title: String, _ day: Day, _ hour: Int, _ minute: Int = 0,
            _ minutes: Int = 60, _ configure: (inout SampleEvent) -> Void = { _ in }
        ) {
            var event = SampleEvent(calendar, title)
            event.start = day
            event.startMinute = hour * 60 + minute
            event.minutes = minutes
            configure(&event)
            events.append(event)
        }

        private mutating func allDay(
            _ calendar: String, _ title: String, _ day: Day, days: Int = 1,
            _ configure: (inout SampleEvent) -> Void = { _ in }
        ) {
            timed(calendar, title, day, 0, 0, days * 1440) {
                $0.isAllDay = true
                configure(&$0)
            }
        }

        private static func weekly(_ weekdays: [WeekdayView] = [], every: UInt32 = 1) -> RepeatView {
            .rule(
                rule: RepeatRuleView(
                    frequency: .weekly, interval: every, weekdays: weekdays, monthly: .dayOfMonth,
                    end: .never))
        }

        private mutating func addSeries(from monday: Day) {
            timed("work", "Team standup", monday, 9, 30, 15) {
                $0.repeats = Self.weekly([.monday, .wednesday, .friday])
                $0.conference = ConferenceView(
                    url: "https://meet.example.com/standup", label: "Example Meet", service: nil,
                    appUrl: nil)
            }
            timed("training", "Morning run", monday + 1, 6, 45, 45) {
                $0.repeats = Self.weekly([.tuesday, .thursday])
                $0.location = "Riverside Park"
            }
            timed("home", "Trash and recycling", monday + 3, 20, 0, 15) {
                $0.repeats = Self.weekly()
                $0.isFree = true
            }
            timed("league", "Under-10 practice", monday + 5, 10, 0, 90) {
                $0.repeats = Self.weekly()
                $0.location = "Field 3, Riverside Park"
            }
        }

        private mutating func addThisWeek(today: Day, monday: Day) {
            // Today is the busy day, with overlaps.
            timed("work", "Roadmap review", today, 10, 0, 90) {
                $0.location = "Room 4B"
                $0.notes = "Bring the Q1 estimates and the list of open questions."
                $0.attendees = Self.guests
                $0.rsvp = .accepted
            }
            timed("work", "Interview: designer", today, 10, 30, 60) {
                $0.status = .tentative
            }
            timed("home", "Dentist", today, 11, 0, 45) {
                $0.location = "Harbor Dental, 210 Pine Street"
                $0.alerts = [.before(minutes: 60), .before(minutes: 15)]
            }
            timed("work", "Lunch with Priya", today, 12, 30, 60) { $0.location = "Corner Café" }
            timed("work", "Budget sync", today, 14, 0, 30) {
                $0.rsvp = .declined
                $0.attendees = Self.guests
            }
            timed("work", "Launch readiness check with support and marketing", today, 14, 0, 60) {
                $0.rsvp = .needsAction
                $0.attendees = Self.guests
            }
            timed("family", "Pick up Sam", today, 15, 15, 30)
            timed("home", "Pasta night", today, 18, 30, 90)
            allDay("work", "Release week", monday, days: 5)
            allDay("family", "Grandma visiting", today, days: 9)
            timed("home", "Book club", today + 1, 19, 0, 120) { $0.isFree = true }
            timed("home", "New Year party", today + 2, 21, 0, 300)
        }

        private mutating func addMonth(_ first: Day) {
            allDay("family", "Mia’s birthday", first + 7) {
                $0.color = "#E67C73"
                $0.type = .birthday
                $0.isFree = true
            }
            allDay("work", "Conference", first + 11, days: 3) { $0.location = "Portland" }
            allDay("home", "Kitchen painting", first + 16, days: 2) { $0.status = .tentative }
            allDay("home", "Library books due", first + 20) { $0.isFree = true }
            allDay("work", "Offsite planning", first + 21) { $0.rsvp = .declined }
            timed("home", "Overnight train", first + 17, 21, 30, 26 * 60) {
                $0.location = "Union Station"
            }
            timed("work", "One-on-one", first + 8, 15, 0, 30)
            timed("work", "Quarterly planning", first + 13, 13, 0, 180)
            timed("family", "Parent-teacher night", first + 14, 18, 0, 60)
            timed("home", "Car inspection", first + 19, 8, 30, 60)
            timed("training", "Swim lesson", first + 22, 17, 0, 45)
            timed("home", "", first + 23, 16, 0, 30)
            let (year, month, _) = first.components
            for (holidayMonth, day, name) in [
                (1, 1, "New Year’s Day"), (2, 14, "Valentine’s Day"), (3, 17, "St. Patrick’s Day"),
                (4, 1, "April Fools’ Day"), (6, 19, "Juneteenth"), (7, 4, "Independence Day"),
                (10, 31, "Halloween"), (11, 11, "Veterans Day"), (12, 25, "Christmas Day"),
                (12, 31, "New Year’s Eve"),
            ] where holidayMonth == month {
                allDay("holidays", name, Day(year: year, month: month, day: day)) {
                    $0.isFree = true
                }
            }
        }

        /// One event that already began and three with an alert at the next full minutes.
        mutating func addAlertsSoon(after now: Date) {
            func add(_ title: String, startingIn minutes: Int, alert: UInt32, at place: String?,
                call: ConferenceView? = nil
            ) {
                let start = now.addingTimeInterval(Double(minutes) * 60)
                let day = context.day(at: start)
                let time = context.calendar.dateComponents([.hour, .minute], from: start)
                timed("home", title, day, time.hour!, time.minute!, 30) {
                    $0.id = "soon-\(minutes)"
                    $0.alerts = [.before(minutes: alert)]
                    $0.location = place
                    $0.conference = call
                }
            }
            add("Laundry", startingIn: -5, alert: 10, at: nil)
            add("Water the plants", startingIn: 11, alert: 10, at: nil)
            add("Coffee with Jordan", startingIn: 17, alert: 15, at: "Corner Café")
            add(
                "Call the plumber", startingIn: 3, alert: 0, at: nil,
                call: ConferenceView(
                    url: "https://meet.example.com/plumber", label: "Example Meet", service: nil,
                    appUrl: nil))
        }

        private static let guests: [AttendeeView] = [
            guest("Priya Raman", "priya@example.com", .accepted, isOrganizer: true),
            guest("Alex Rivera", "alex@example.com", .accepted, isSelf: true),
            guest("Jordan Lee", "jordan@example.com", .tentative),
            guest("Morgan Diaz", "morgan@example.com", .needsAction, isOptional: true),
        ]

        private static func guest(
            _ name: String, _ email: String, _ rsvp: RsvpView, isSelf: Bool = false,
            isOrganizer: Bool = false, isOptional: Bool = false
        ) -> AttendeeView {
            AttendeeView(
                name: name, email: email, rsvp: rsvp, isSelf: isSelf, isOrganizer: isOrganizer,
                isOptional: isOptional, isResource: false)
        }
    }

    nonisolated extension CalendarView {
        static func sample(
            id: String, source: CalendarSource, name: String, color: String,
            link: LinkStatus? = nil
        ) -> CalendarView {
            let isLocal = source == .local
            return CalendarView(
                id: id, source: source, name: name, color: color, visible: true, accountName: nil,
                capabilities: CalendarCapabilities(
                    editEvents: isLocal, editCalendar: true, deleteCalendar: true, guests: false,
                    conference: false, attachments: false, visibility: false,
                    availability: isLocal, eventTypes: false, eventColors: isLocal, sharing: false),
                defaultAlerts: nil, muted: false, link: link)
        }
    }

    extension AppModel {
        /// A model over sample data that keeps its preferences to itself.
        static func sample(withGoogle: Bool = false) -> AppModel {
            AppModel(
                engine: EngineClient { SampleEngine(withGoogle: withGoogle, withReminders: true) },
                defaults: UserDefaults(suiteName: "dev.abdeen.calendar.preview") ?? .standard,
                google: GoogleAccounts(clientID: "sample", browser: SampleSignInBrowser()),
                reminders: RemindersConnection(bridge: nil, state: .connected))
        }
    }

    extension View {
        /// Puts a started sample model in the environment, for previews.
        func sampleModel(withGoogle: Bool = false) -> some View {
            modifier(SampleModelModifier(model: .sample(withGoogle: withGoogle)))
        }
    }

    private struct SampleModelModifier: ViewModifier {
        @State var model: AppModel

        func body(content: Content) -> some View {
            content
                .environment(model)
                .task { await model.start() }
        }
    }
#endif
