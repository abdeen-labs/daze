#if os(macOS)
    import DazeFFI
    import Foundation

    /// Chooses the event the menu bar item names and the calls it offers to join, and words the
    /// time left.
    nonisolated enum MenuBarNextEvent {
        /// An event that starts this soon replaces one still in progress. `CallWindow` lets people
        /// join a call equally early.
        static let handover: Int64 = 10 * 60_000

        /// The event in progress or the next one within `lead`.
        static func event(
            in occurrences: [OccurrenceView], nowMs: Int64, lead: MenuBarOptions.Lead,
            context: DateContext
        ) -> OccurrenceView? {
            let events = occurrences.filter { counts($0) && $0.endMs > nowMs }
            let current = events.filter { $0.startMs <= nowMs }.max { $0.startMs < $1.startMs }
            let next = events.filter { $0.startMs > nowMs }.min { $0.startMs < $1.startMs }
            guard let next, isNear(next, nowMs: nowMs, lead: lead, context: context) else {
                return current
            }
            return current == nil || next.startMs - nowMs <= handover ? next : current
        }

        /// Events whose call can be joined now, the latest to start first.
        static func calls(in occurrences: [OccurrenceView], nowMs: Int64) -> [OccurrenceView] {
            occurrences
                .filter {
                    counts($0) && $0.hasConference
                        && CallWindow.isJoinable(
                            startMs: $0.startMs, endMs: $0.endMs, nowMs: nowMs)
                }
                .sorted { $0.startMs > $1.startMs }
        }

        /// When the item could next look different. Nil when nothing in `occurrences` will
        /// change it.
        static func nextChange(
            in occurrences: [OccurrenceView], nowMs: Int64, options: MenuBarOptions,
            context: DateContext
        ) -> Int64? {
            var moments: [Int64] = []
            for event in occurrences
            where counts(event) && (options.showsNextEvent || event.hasConference) {
                moments += [event.startMs - handover, event.startMs, event.endMs]
                if options.showsNextEvent, options.lead != .today {
                    moments.append(event.startMs - Int64(options.lead.rawValue) * minute)
                }
            }
            if options.showsNextEvent,
                let event = event(
                    in: occurrences, nowMs: nowMs, lead: options.lead, context: context),
                event.startMs > nowMs
            {
                moments.append(
                    event.startMs - Int64(minutes(until: event.startMs, nowMs: nowMs) - 1) * minute)
            }
            return moments.filter { $0 > nowMs }.min()
        }

        /// "Roadmap review in 12 min", or "in 12 min" when titles are hidden.
        static func text(
            for event: OccurrenceView, nowMs: Int64, options: MenuBarOptions, locale: Locale
        ) -> String {
            let time = timeLeft(
                startMs: event.startMs, nowMs: nowMs, width: .abbreviated, locale: locale)
            guard !options.hidesTitles else { return time }
            return "\(shortened(event.displayTitle, to: options.titleLimit)) \(time)"
        }

        /// "in 12 min", or "now" once the event has started.
        static func timeLeft(
            startMs: Int64, nowMs: Int64, width: Duration.UnitsFormatStyle.UnitWidth, locale: Locale
        ) -> String {
            guard startMs > nowMs else {
                return String(
                    localized: "now",
                    comment: "Menu bar: an event is in progress. Follows its title.")
            }
            let length = Duration.seconds(minutes(until: startMs, nowMs: nowMs) * 60).formatted(
                .units(allowed: [.hours, .minutes], width: width).locale(locale))
            return String(
                localized: "in \(length)",
                comment:
                    "Menu bar: time until an event starts, such as in 12 min. Follows its title.")
        }

        /// The title on one line, cut to at most `limit` characters with "…" in place of the rest.
        static func shortened(_ title: String, to limit: Int) -> String {
            let title = title.split(whereSeparator: \.isWhitespace).joined(separator: " ")
            guard title.count > limit else { return title }
            let kept = title.prefix(limit - 1)
            return kept.trimmingCharacters(in: .whitespaces) + "…"
        }

        private static let minute: Int64 = 60_000

        /// Minutes left, rounded up so that the last one reads "1 min" until the start.
        private static func minutes(until startMs: Int64, nowMs: Int64) -> Int {
            Int((startMs - nowMs + minute - 1) / minute)
        }

        /// Whether an event takes up the user's time: not all-day, declined, canceled, or free.
        private static func counts(_ occurrence: OccurrenceView) -> Bool {
            occurrence.allDay == nil && !occurrence.isFree && occurrence.treatment != .declined
        }

        private static func isNear(
            _ event: OccurrenceView, nowMs: Int64, lead: MenuBarOptions.Lead, context: DateContext
        ) -> Bool {
            switch lead {
            case .today: context.day(atMs: event.startMs) == context.day(atMs: nowMs)
            default: event.startMs - nowMs <= Int64(lead.rawValue) * minute
            }
        }
    }
#endif
