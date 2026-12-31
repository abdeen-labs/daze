#if DEBUG
    import DazeFFI
    import Foundation

    /// In-memory sample mirroring rules and display settings.
    nonisolated struct SampleMirroring {
        var rules: [MirroringRuleView] = []
        var showsCopies = false

        mutating func fill(now: Date) {
            func rule(
                _ id: String, from source: (String?, String), to destination: (String, String),
                name: String? = nil, enabled: Bool = true, waiting: MirroringWaitView? = nil,
                candidate: MirroringCandidateView? = nil
            ) -> MirroringRuleView {
                MirroringRuleView(
                    id: id, name: name, enabled: enabled,
                    source: MirroredCalendarView(
                        id: source.0, name: source.1, color: nil, accountName: nil),
                    destination: MirroredCalendarView(
                        id: destination.0, name: destination.1, color: nil, accountName: nil),
                    options: defaultMirroringOptions(),
                    status: MirroringStatusView(
                        lastRunMs: waiting == nil && enabled ? now.ms - 4 * 60_000 : nil,
                        waiting: waiting, refused: 0, problem: nil, isWorking: false),
                    candidate: candidate)
            }
            rules = [
                rule("mirror-1", from: ("work", "Work"), to: ("home", "Home")),
                rule(
                    "mirror-2", from: (nil, "Home"), to: ("training", "Training"),
                    waiting: .unconfirmed(calendar: "Home", calendarId: "home"),
                    candidate: MirroringCandidateView(
                        calendarId: "home", name: "Home", color: "#33B679",
                        accountName: "iCloud", isReadOnly: false, isSubscribed: false,
                        namesake: nil)),
                rule(
                    "mirror-3", from: ("league", "Riverside Soccer League"),
                    to: ("family", "Family"), name: "Soccer",
                    waiting: .failed(calendar: "Riverside Soccer League")),
                rule(
                    "mirror-4", from: ("training", "Training"), to: ("work", "Work"),
                    enabled: false),
            ]
        }
    }

    nonisolated extension SampleEngine {
        func mirroringRules() throws -> [MirroringRuleView] {
            read { state in
                state.mirroring.rules.map { rule in
                    var rule = rule
                    rule.source = state.mirrored(rule.source)
                    rule.destination = state.mirrored(rule.destination)
                    return rule
                }
            }
        }

        func mirroringDestinations() throws -> [String] {
            read { state in
                state.calendars
                    .filter { $0.capabilities.editEvents && $0.source != .iCloud }.map(\.id)
            }
        }

        func saveMirroringRule(draft: MirroringRuleDraft) throws -> String {
            try change(events: true, settings: true) { state in
                if let id = draft.id {
                    let index = try state.mirroringIndex(id)
                    state.mirroring.rules[index].name = draft.name
                    state.mirroring.rules[index].enabled = draft.enabled
                    state.mirroring.rules[index].options = draft.options
                    return id
                }
                let isTaken = state.mirroring.rules.contains {
                    $0.source.id == draft.sourceId && $0.destination.id == draft.destinationId
                }
                guard draft.sourceId != draft.destinationId, !isTaken else {
                    throw DazeError.InvalidInput(message: "the same calendars", field: .general)
                }
                func end(_ id: String) throws -> MirroredCalendarView {
                    let calendar = state.calendars[try state.calendarIndex(id)]
                    return MirroredCalendarView(
                        id: id, name: calendar.name, color: nil, accountName: nil)
                }
                let rule = MirroringRuleView(
                    id: state.makeID("mirror"), name: draft.name, enabled: draft.enabled,
                    source: try end(draft.sourceId), destination: try end(draft.destinationId),
                    options: draft.options,
                    status: MirroringStatusView(
                        lastRunMs: draft.enabled ? Date.now.ms : nil, waiting: nil, refused: 0,
                        problem: nil, isWorking: false),
                    candidate: nil)
                state.mirroring.rules.append(rule)
                return rule.id
            }
        }

        func confirmMirroringSource(ruleId: String, calendarId: String) throws {
            try change(events: true, settings: true) { state in
                let index = try state.mirroringIndex(ruleId)
                state.mirroring.rules[index].source.id = calendarId
                state.mirroring.rules[index].status.waiting = nil
                state.mirroring.rules[index].candidate = nil
                state.mirroring.rules[index].status.lastRunMs = Date.now.ms
            }
        }

        func setMirroringRuleEnabled(ruleId: String, enabled: Bool) throws {
            try change(events: true, settings: true) { state in
                state.mirroring.rules[try state.mirroringIndex(ruleId)].enabled = enabled
            }
        }

        func deleteMirroringRule(ruleId: String, keepCopies: Bool) throws {
            try change(events: true, settings: true) { state in
                let rule = state.mirroring.rules[try state.mirroringIndex(ruleId)]
                if keepCopies {
                    state.events += state.copies(of: rule).map { copy in
                        var event = copy
                        event.mirroredFrom = nil
                        return event
                    }
                }
                state.mirroring.rules.removeAll { $0.id == ruleId }
            }
        }

        func showsMirroredCopies() throws -> Bool { read { $0.mirroring.showsCopies } }

        func setShowsMirroredCopies(shows: Bool) throws {
            change(events: true, settings: true) { $0.mirroring.showsCopies = shows }
        }
    }

    nonisolated extension SampleEngine.State {
        fileprivate func mirroringIndex(_ id: String) throws -> Int {
            guard let index = mirroring.rules.firstIndex(where: { $0.id == id }) else {
                throw DazeError.NotFound(message: id)
            }
            return index
        }

        fileprivate func mirrored(_ end: MirroredCalendarView) -> MirroredCalendarView {
            guard let calendar = calendars.first(where: { $0.id == end.id }) else {
                return MirroredCalendarView(
                    id: nil, name: end.name, color: nil, accountName: nil)
            }
            return MirroredCalendarView(
                id: calendar.id, name: calendar.name, color: calendar.color,
                accountName: calendar.accountName)
        }

        /// Synthesized mirrored copies generated on demand from active rules.
        var mirroredEvents: [SampleEvent] { mirroring.rules.flatMap(copies(of:)) }

        /// Events to display, omitting mirrored copies whose source calendar is already visible
        /// unless `showsCopies` is enabled.
        var shownEvents: [SampleEvent] {
            let visible = Set(calendars.filter(\.visible).map(\.id))
            let rules = mirroring.rules.filter { rule in
                mirroring.showsCopies || rule.source.id.map(visible.contains) != true
            }
            return events + rules.flatMap(copies(of:))
        }

        fileprivate func copies(of rule: MirroringRuleView) -> [SampleEvent] {
            guard rule.enabled, rule.status.waiting == nil, let destination = rule.destination.id,
                let source = calendars.first(where: { $0.id == rule.source.id })
            else { return [] }
            let options = rule.options
            let sources = events.filter { event in
                event.calendarID == source.id && event.status != .cancelled
                    && event.rsvp != .declined && (options.includesFree || !event.isFree)
                    && (options.includesAllDay || !event.isAllDay)
                    && (options.includesUnanswered || event.rsvp != .needsAction)
            }
            return sources.map { event in
                var copy = event
                copy.id = "\(rule.id)-\(event.id)"
                copy.seriesID = event.seriesID.map { "\(rule.id)-\($0)" }
                copy.calendarID = destination
                if case .text(let text) = options.title { copy.title = text }
                if !options.includesLocation { copy.location = nil }
                if !options.includesNotes { copy.notes = nil }
                copy.alerts = []
                (copy.attendees, copy.attachments) = ([], [])
                (copy.conference, copy.color, copy.url, copy.rsvp) = (nil, nil, nil, nil)
                copy.mirroredFrom = source.name
                return copy
            }
        }
    }
#endif
