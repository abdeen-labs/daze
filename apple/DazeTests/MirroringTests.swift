import DazeFFI
import Foundation
import Testing

@testable import Daze

@MainActor
struct MirroringTests {
    @MainActor private struct Page {
        let temporary: TemporaryEngine
        let commands: SettingsCommands
        let model: MirroringSettingsModel
        let work: CalendarView
        let home: CalendarView

        init() throws {
            temporary = try TemporaryEngine()
            commands = SettingsCommands(engine: temporary.client)
            model = MirroringSettingsModel(commands: commands)
            work = try temporary.engine.createLocalCalendar(name: "Work", color: "#1A73E8")
            home = try temporary.engine.createLocalCalendar(name: "Home", color: "#33B679")
        }

        /// Creates and saves a Work-to-Home rule through the editor model.
        func addRule() async throws -> MirroringRuleView {
            let editor = editor(nil)
            editor.sourceID = work.id
            editor.destinationID = home.id
            #expect(await editor.save())
            await model.load()
            return try #require(model.rules.value?.first)
        }

        func editor(_ rule: MirroringRuleView?) -> MirroringEditorModel {
            let others = (model.rules.value ?? []).filter { $0.id != rule?.id }
            return MirroringEditorModel(rule, others: others, engine: temporary.client)
        }

        /// Returns visible occurrences for the given day range.
        func shown(on day: Range<Int64>) throws -> [OccurrenceView] {
            try temporary.engine.occurrences(startMs: day.lowerBound, endMs: day.upperBound)
        }
    }

    private static func rule(
        name: String? = nil, enabled: Bool = true, _ status: MirroringStatusView,
        candidate: MirroringCandidateView? = nil
    ) -> MirroringRuleView {
        func end(_ name: String) -> MirroredCalendarView {
            MirroredCalendarView(id: name, name: name, color: nil, accountName: nil)
        }
        return MirroringRuleView(
            id: "rule", name: name, enabled: enabled, source: end("Work"),
            destination: end("Personal"), options: defaultMirroringOptions(), status: status,
            candidate: candidate)
    }

    private static func status(
        lastRunMs: Int64? = nil, waiting: MirroringWaitView? = nil, refused: UInt32 = 0,
        problem: String? = nil
    ) -> MirroringStatusView {
        MirroringStatusView(
            lastRunMs: lastRunMs, waiting: waiting, refused: refused, problem: problem,
            isWorking: false)
    }

    // MARK: Wording

    @Test func aRuleSaysWhatHoldsItUp() {
        let now = Date(timeIntervalSince1970: 1_800_000_000)
        let wording = MirroringWording(locale: .us)
        func text(_ rule: MirroringRuleView) -> String { wording.status(of: rule, now: now).text }
        #expect(MirroringWording.title(of: Self.rule(Self.status())) == "Work to Personal")
        #expect(text(Self.rule(Self.status(lastRunMs: now.ms - 240_000))) == "Updated 4 minutes ago")
        // Tolerate slight clock skew when `lastRunMs` is just ahead of `now`.
        #expect(text(Self.rule(Self.status(lastRunMs: now.ms + 500))) == "Updated just now")
        let refused = Self.status(
            lastRunMs: now.ms, refused: 2, problem: "Google rejected the title.")
        #expect(
            text(Self.rule(refused)) == "2 events couldn’t be copied. Google rejected the title.")
        // Disabled rules do not display waiting warnings.
        let waiting = Self.status(waiting: .failed(calendar: "Work"))
        #expect(wording.status(of: Self.rule(waiting), now: now).isWarning)
        #expect(!wording.status(of: Self.rule(enabled: false, waiting), now: now).isWarning)
    }

    @Test func theQuestionAboutACalendarSaysWhatIsUnusualAboutIt() {
        func question(
            _ name: String, isReadOnly: Bool = false, isSubscribed: Bool = false,
            namesake: String? = nil
        ) -> MirroringWording.Question {
            let candidate = MirroringCandidateView(
                calendarId: "work", name: name, color: "#336699", accountName: "iCloud",
                isReadOnly: isReadOnly, isSubscribed: isSubscribed, namesake: namesake)
            let rule = Self.rule(
                name: "Mornings", Self.status(waiting: .unconfirmed(calendar: name, calendarId: "work")),
                candidate: candidate)
            return MirroringWording.question(about: candidate, for: rule)
        }
        let plain = question("Work")
        #expect(plain.facts == "iCloud" && plain.warnings.isEmpty)
        #expect(plain.purpose.hasPrefix("“Mornings” will copy events from this calendar to “Personal”."))

        let odd = question("Job", isReadOnly: true, isSubscribed: true, namesake: "work")
        #expect(odd.facts == "iCloud, read-only, subscribed")
        #expect(
            odd.warnings == [
                "The rule copies from “Work”, but this calendar is named “Job”.",
                "You have another iCloud calendar named “work”.",
            ])
    }

    // MARK: Editor

    @Test func aRuleNeedsTwoCalendarsThatNoOtherRuleUses() async throws {
        let page = try Page()
        _ = try await page.addRule()
        let editor = page.editor(nil)
        #expect(editor.problem == .noCalendars)
        editor.sourceID = page.work.id
        editor.destinationID = page.home.id
        #expect(editor.problem == .taken)
        // Switching the source to the current destination clears the destination selection.
        editor.sourceID = page.home.id
        #expect(editor.destinationID == nil)
        editor.destinationID = page.work.id
        #expect(editor.problem == nil)
        editor.titleText = String(repeating: "x", count: 201)
        #expect(editor.problem == .longTitle)
        editor.usesOriginalTitle = true
        #expect(await editor.save())
    }

    @Test func whatTheSheetSavesComesBackWhenItOpensAgain() async throws {
        let page = try Page()
        let rule = try await page.addRule()
        let editor = page.editor(rule)
        #expect(!editor.usesOriginalTitle && editor.titleText == "Busy")
        editor.name = "  Mornings "
        editor.titleText = " Taken "
        editor.options.weeksAhead = 26
        editor.options.includesAllDay = false
        editor.options.includesLocation = true
        #expect(await editor.save())
        await page.model.load()

        let changed = try #require(page.model.rules.value?.first)
        #expect(changed.name == "Mornings")
        #expect(changed.source.name == "Work" && changed.destination.name == "Home")
        let again = page.editor(changed)
        #expect(again.titleText == "Taken")
        #expect(again.options.weeksAhead == 26)
        #expect(!again.options.includesAllDay && again.options.includesLocation)
        again.name = " "
        #expect(await again.save())
        await page.model.load()
        #expect(page.model.rules.value?.first?.name == nil)
    }

    @Test func aRuleThatIsGoneCannotBeSaved() async throws {
        let page = try Page()
        let editor = page.editor(try await page.addRule())
        await page.model.delete(ruleID: try #require(editor.rule?.id), keepingCopies: false)
        #expect(!(await editor.save()))
        #expect(
            editor.failure?.message == "This mirroring rule or calendar no longer exists.")
    }

    // MARK: Settings page

    @Test func onlyWritableCalendarsCanReceiveCopies() async throws {
        let page = try Page()
        await page.model.load()
        #expect(Set(page.model.destinations).isSuperset(of: [page.work.id, page.home.id]))
        #expect(!page.model.showsCopies.value)
    }

    @Test func aFailedChangeGoesBackToWhatTheEngineHas() async throws {
        let page = try Page()
        let rule = try await page.addRule()
        try page.temporary.engine.deleteMirroringRule(ruleId: rule.id, keepCopies: false)
        await page.model.setEnabled(false, ruleID: rule.id)
        #expect(page.model.rules.value?.first?.enabled == true)
        #expect(page.commands.notice?.title == "Couldn’t update mirroring")
    }

    @Test func copiesAppearWithoutTheirSourceAndCanBeKept() async throws {
        let page = try Page()
        let engine = page.temporary.engine
        let context = DateContext.current
        let day = context.day(at: .now) + 1
        let instants = context.instants(in: day..<day + 1)
        let start = context.date(on: day, hour: 12, minute: 0).ms
        var draft = try engine.draftForNewEvent(
            startMs: start, endMs: start + 3_600_000, allDay: false)
        draft.calendarId = page.work.id
        draft.title = "Dentist"
        _ = try engine.saveEvent(draft: draft, scope: .allEvents)
        let rule = try await page.addRule()
        await page.model.setShowsCopies(true)
        // Wait for the engine's debounced mirroring pass to complete.
        for _ in 0..<100 where try page.shown(on: instants).count < 2 {
            try await Task.sleep(for: .milliseconds(100))
        }
        #expect(try page.shown(on: instants).map(\.title).sorted() == ["Busy", "Dentist"])

        await page.model.setShowsCopies(false)
        #expect(try page.shown(on: instants).map(\.title) == ["Dentist"])
        let hidden = CalendarPatch(name: nil, color: nil, visible: false, muted: nil)
        _ = try engine.updateCalendar(calendarId: page.work.id, patch: hidden)
        let copy = try #require(try page.shown(on: instants).first)
        #expect(copy.title == "Busy" && !copy.canEdit)
        let detail = try engine.eventDetail(eventId: copy.eventId, key: copy.key)
        #expect(detail.mirroredFrom == "Work" && detail.effectiveAlerts.isEmpty)

        await page.model.delete(ruleID: rule.id, keepingCopies: true)
        #expect(page.model.rules.value == [])
        let kept = try #require(try page.shown(on: instants).first)
        #expect(kept.title == "Busy" && kept.canEdit)
    }
}
