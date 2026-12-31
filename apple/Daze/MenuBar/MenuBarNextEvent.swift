#if os(macOS)
    import DazeFFI
    import Foundation

    /// Selects the next event and joinable calls for the menu bar item, and formats countdown text.
    nonisolated enum MenuBarNextEvent {
        /// Lead time (10 minutes) before an upcoming event takes precedence over an in-progress
        /// event; matches `CallWindow` join lead time.
        static let handover: Int64 = 10 * 60_000

        /// Returns the current in-progress event or the next event starting within `lead`.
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

        /// Joinable conference events ordered by start time descending.
        static func calls(in occurrences: [OccurrenceView], nowMs: Int64) -> [OccurrenceView] {
            occurrences
                .filter {
                    counts($0) && $0.hasConference
                        && CallWindow.isJoinable(
                            startMs: $0.startMs, endMs: $0.endMs, nowMs: nowMs)
                }
                .sorted { $0.startMs > $1.startMs }
        }

        /// Next timestamp (in ms) when the menu bar display can change, or nil if no further
        /// changes apply.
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

        /// Collapses whitespace to a single line and truncates to at most `limit` characters with
        /// an ellipsis.
        static func shortened(_ title: String, to limit: Int) -> String {
            let title = title.split(whereSeparator: \.isWhitespace).joined(separator: " ")
            guard title.count > limit else { return title }
            let kept = title.prefix(limit - 1)
            return kept.trimmingCharacters(in: .whitespaces) + "…"
        }

        private static let minute: Int64 = 60_000

        /// Remaining minutes rounded up so the final minute displays as "1 min" until start.
        private static func minutes(until startMs: Int64, nowMs: Int64) -> Int {
            Int((startMs - nowMs + minute - 1) / minute)
        }

        /// Returns true for timed, non-free events that are not declined or canceled.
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
