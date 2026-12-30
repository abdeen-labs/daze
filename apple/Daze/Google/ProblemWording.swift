import DazeFFI
import Foundation

/// The person's decision about a conflict, one for each field that differs.
nonisolated struct ConflictChoices: Equatable, Sendable {
    /// True keeps this device's version.
    private var kept: [FieldView: Bool] = [:]
    let fields: [FieldView]

    init(fields: [ConflictFieldView]) {
        self.fields = fields.map(\.field)
    }

    func keepsMine(_ field: FieldView) -> Bool? { kept[field] }

    mutating func choose(mine: Bool, for field: FieldView) { kept[field] = mine }

    mutating func chooseAll(mine: Bool) {
        for field in fields { kept[field] = mine }
    }

    /// What to tell the engine, or nil while a field has no choice.
    var decision: [FieldChoice]? {
        let choices = fields.compactMap { field in
            kept[field].map { FieldChoice(field: field, keepMine: $0) }
        }
        return choices.count == fields.count ? choices : nil
    }
}

/// One side of a conflict in words.
nonisolated struct ConflictSide: Equatable, Sendable {
    struct Line: Equatable, Sendable {
        var text: String
        /// The other side doesn't have this. Only set in lists, such as guests.
        var isOnlyHere = false
    }

    var lines: [Line]
    /// `#RRGGBB`, for a color.
    var color: String?
}

/// Puts problems into words, with dates and times in the person's format.
nonisolated struct ProblemWording: Sendable {
    let context: DateContext

    static func label(_ field: FieldView) -> LocalizedStringResource {
        switch field {
        case .title: "Title"
        case .time: "Date and time"
        case .location: "Location"
        case .notes: "Notes"
        case .link: "Link"
        case .guests: "Guests"
        case .reply: "Your reply"
        case .alerts: "Alerts on Google"
        case .meeting: "Video call"
        case .availability: "Show as"
        case .visibility: "Visibility"
        case .color: "Color"
        case .attachments: "Attachments"
        case .details: "Event settings"
        case .status: "Status"
        }
    }

    func sides(of field: ConflictFieldView) -> (mine: ConflictSide, theirs: ConflictSide) {
        (
            side(field.mine, beside: field.theirs, of: field.field),
            side(field.theirs, beside: field.mine, of: field.field)
        )
    }

    /// The person's own version alone, for an event that was deleted elsewhere.
    func mine(of field: ConflictFieldView) -> ConflictSide {
        side(field.mine, beside: field.mine, of: field.field)
    }

    private func side(
        _ value: ConflictValueView, beside other: ConflictValueView, of field: FieldView
    ) -> ConflictSide {
        switch field {
        case .time:
            var lines = value.time.map(time) ?? []
            // A rule that neither side has isn't worth a line.
            if let repeats = value.repeat, repeats != .none || (other.repeat ?? .none) != .none {
                lines.append(self.repeats(repeats, start: value.time.map(Self.startDay)))
            }
            return ConflictSide(lines: lines.map { .init(text: $0) })
        case .guests, .attachments:
            // The engine joins a list with commas, which neither an address nor a link has
            // followed by a space.
            let (here, there) = (Self.items(value.text), Set(Self.items(other.text)))
            guard !here.isEmpty else { return Self.nothing(field) }
            return ConflictSide(
                lines: here.map { .init(text: $0, isOnlyHere: !there.contains($0)) })
        case .color where value.text.hasPrefix("#"):
            return ConflictSide(lines: [], color: value.text)
        default:
            let text = GoogleSentence.shown(value.text)
            return text.isEmpty ? Self.nothing(field) : ConflictSide(lines: [.init(text: text)])
        }
    }

    private static func items(_ text: String) -> [String] {
        text.split(separator: ", ").map(String.init)
    }

    private static func nothing(_ field: FieldView) -> ConflictSide {
        let text =
            switch field {
            case .title: String(localized: "No title")
            case .guests: String(localized: "No guests")
            default: String(localized: "Nothing")
            }
        return ConflictSide(lines: [.init(text: text)])
    }

    // MARK: Times

    private static func startDay(_ time: EventTimeView) -> Day {
        switch time {
        case .allDay(let start, _): Day(start)
        case .timed(let start, _, _, _): WallTime(start).day
        }
    }

    /// The date, the time, and the zone when it isn't the device's. All on the event's own
    /// clock, which is what was changed.
    private func time(_ time: EventTimeView) -> [String] {
        let clock = context.wallClock
        let date = clock.style.weekday(.abbreviated).month(.abbreviated).day().year()
        switch time {
        case .allDay(let start, let afterLast):
            let (first, last) = (Day(start), Day(afterLast) - 1)
            let days =
                last > first
                ? Self.range(clock.format(first, date), clock.format(last, date))
                : clock.format(first, date)
            return [days, String(localized: "All day")]
        case .timed(let start, let startZone, let end, let endZone):
            let (first, last) = (WallTime(start), WallTime(end))
            let hours = clock.style.hour().minute()
            var lines =
                first.day == last.day
                ? [
                    first.gmtDate.formatted(date),
                    Self.range(first.gmtDate.formatted(hours), last.gmtDate.formatted(hours)),
                ]
                : [
                    Self.range(
                        first.gmtDate.formatted(date.hour().minute()),
                        last.gmtDate.formatted(date.hour().minute()))
                ]
            let device = context.calendar.timeZone.identifier
            let zones = [startZone, endZone].compactMap(\.self).map { ZoneName.city($0) }
            if startZone != endZone {
                lines.append(zones.joined(separator: " → "))
            } else if let startZone, startZone != device {
                lines.append(String(localized: "\(ZoneName.city(startZone)) time"))
            }
            return lines
        }
    }

    private static func range(_ start: String, _ end: String) -> String {
        String(localized: "\(start) – \(end)", comment: "A range of dates or times.")
    }

    private func repeats(_ view: RepeatView, start: Day?) -> String {
        switch view {
        case .none: String(localized: "Doesn’t repeat")
        case .custom: String(localized: "Repeats on a custom schedule")
        case .rule(let rule): rule.summary(start: start ?? Day(number: 0), in: context)
        }
    }
}
