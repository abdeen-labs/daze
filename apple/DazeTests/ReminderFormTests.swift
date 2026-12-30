import DazeFFI
import Foundation
import Testing

@testable import Daze

@MainActor
struct ReminderFormTests {
    private let today = Day(year: 2027, month: 1, day: 13)

    private func form(_ change: (inout ReminderDraft) -> Void = { _ in }) -> ReminderForm {
        var draft = ReminderDraft(
            id: "a", key: "", listId: "home", title: "Plants", notes: nil, url: nil,
            due: ReminderDueView(day: today, minute: nil), repeat: .none, priority: .none)
        change(&draft)
        func list(_ id: String, _ account: String, canEdit: Bool = true) -> ReminderListView {
            ReminderListView(
                id: id, title: id, color: "#336699", accountId: account, account: account,
                canEdit: canEdit, isVisible: true, isDefault: false)
        }
        return ReminderForm(
            draft: draft,
            lists: [
                list("home", "icloud"), list("shared", "icloud", canEdit: false),
                list("errands", "icloud"), list("office", "exchange"),
            ],
            context: .test(), today: today)
    }

    @Test func openingAReminderChangesNothing() {
        let rule = RepeatRuleView(
            frequency: .weekly, interval: 2, weekdays: [], monthly: .dayOfMonth, end: .never)
        let form = form {
            $0.notes = ""
            $0.url = "tel:+15550100"
            $0.repeat = .rule(rule: rule)
        }
        #expect(!form.isChanged)
        #expect(form.checkForSaving() == nil)
    }

    @Test func addingATimeToAReminderWithoutADateMeansToday() {
        let form = form { $0.due = nil }
        form.setMinute(600)
        #expect(form.draft.due == ReminderDueView(day: today, minute: 600))
    }

    /// EventKit refuses a repeating reminder without a due date.
    @Test func removingTheDateRemovesTheTimeAndTheRepeat() {
        let form = form { $0.due = ReminderDueView(day: self.today, minute: 600) }
        form.repeatChoice = .preset(.weekly)
        #expect(form.draft.repeat != .none)
        form.setDay(nil)
        #expect(form.draft.due == nil)
        #expect(form.draft.repeat == .none)
        form.setDay(today)
        #expect(form.minute == nil)
    }

    @Test func offersOnlyListsItCanMoveTo() {
        #expect(form().lists.map(\.id) == ["home", "errands"])
        #expect(form { $0.id = nil }.lists.map(\.id) == ["home", "errands", "office"])
    }

    @Test func completesALinkAndRefusesWhatIsNone() {
        let form = form()
        form.link = "example.com/list"
        #expect(form.checkForSaving() == nil)
        #expect(form.draft.url == "https://example.com/list")
        form.link = "not a link"
        #expect(form.checkForSaving() == .link)
        #expect(form.problem(in: .link) != nil)
    }

    @Test func anErrorFromTheEngineStaysUntilTheFormChanges() {
        let form = form()
        form.title = "Water plants"
        form.beginSaving()
        form.saveFailed(DazeError.InvalidInput(message: "no", field: .time))
        #expect(!form.isSaving)
        #expect(form.problem(in: .due) != nil)
        form.setDay(today + 1)
        #expect(form.problem(in: .due) == nil)
    }
}
