import DazeFFI
import Foundation

/// State of the reminder editor.
///
/// `draft` is what gets saved. Fields that weren't changed are returned as they came, so the
/// engine writes only the others.
@Observable
final class ReminderForm: RepeatEditing, Identifiable {
    enum Field: Hashable, Sendable {
        case due, repeats, link
        /// Shown at the top, for an error that isn't about one field.
        case form
    }

    let original: ReminderDraft
    let context: DateContext
    private let today: Day
    /// The lists it can be in. A reminder can't move to a list of another account.
    let lists: [ReminderListView]
    let originalRepeat: RepeatState
    let originalStartDay: Day

    var title: String
    var notes: String
    var link: String
    var listID: String
    var priority: ReminderPriorityView
    private(set) var day: Day?
    /// Minutes after midnight. Nil for a date without a time.
    private(set) var minute: Int?
    var repeats: RepeatState

    private(set) var isSaving = false
    private var showsProblems = false
    private var failure: (field: Field, message: String, draft: ReminderDraft)?

    init(draft: ReminderDraft, lists: [ReminderListView], context: DateContext, today: Day) {
        original = draft
        self.context = context
        self.today = today
        let own = lists.first { $0.id == draft.listId }
        self.lists = lists.filter {
            $0.canEdit && (draft.id == nil || $0.accountId == own?.accountId)
        }
        title = draft.title
        notes = draft.notes ?? ""
        link = draft.url ?? ""
        listID = draft.listId
        priority = draft.priority
        day = draft.due?.day
        minute = draft.due?.minute
        let start = draft.due?.day ?? today
        originalStartDay = start
        let repeats = RepeatState(draft.repeat, start: start)
        self.repeats = repeats
        originalRepeat = repeats
    }

    var isNew: Bool { original.id == nil }
    var list: ReminderListView? { lists.first { $0.id == listID } }

    // MARK: Due date

    /// A reminder without a date has no time and doesn't repeat.
    func setDay(_ day: Day?) {
        self.day = day
        guard day == nil else { return }
        minute = nil
        repeats.choice = .never
    }

    func setMinute(_ minute: Int?) {
        if minute != nil, day == nil { day = today }
        self.minute = minute
    }

    var due: ReminderDueView? { day.map { ReminderDueView(day: $0, minute: minute) } }

    // MARK: Repeat

    var startDay: Day { day ?? originalStartDay }
    var savedRepeat: RepeatView { original.repeat }
    var repeatProblem: String? { problem(in: .repeats) }

    func countName(_ count: Int) -> LocalizedStringResource {
        count == 1 ? LocalizedStringResource("time") : LocalizedStringResource("times")
    }

    // MARK: Saving

    var draft: ReminderDraft {
        var draft = original
        draft.listId = listID
        draft.title = title
        draft.notes = Self.text(notes, original.notes)
        draft.url = Self.text(link, original.url)
        if draft.url != original.url, let text = draft.url {
            draft.url = WebLink.completed(text) ?? text
        }
        draft.due = due
        draft.repeat = due == nil ? .none : repeatView
        draft.priority = priority
        return draft
    }

    private static func text(_ text: String, _ original: String?) -> String? {
        if text == original ?? "" { return original }
        return text.isEmpty ? nil : text
    }

    var isChanged: Bool { draft != original }

    /// The Reminders app has no reminders without a title either.
    var canSave: Bool {
        !isSaving && !title.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    func problem(in field: Field) -> String? {
        // A failed save stays on show until the form changes.
        if let failure, failure.field == field, failure.draft == draft { return failure.message }
        return localProblem(in: field)
    }

    private func localProblem(in field: Field) -> String? {
        switch field {
        case .repeats:
            guard due != nil, isRepeatChanged, case .until(let last) = rule?.end,
                Day(last) < startDay
            else { return nil }
            return String(localized: "End date is before the due date.")
        case .link where showsProblems:
            guard !link.isEmpty, link != original.url, WebLink.completed(link) == nil else {
                return nil
            }
            return String(localized: "Enter a valid URL.")
        default: return nil
        }
    }

    /// Checks the form before a save. Returns the first field that needs attention.
    func checkForSaving() -> Field? {
        showsProblems = true
        return [Field.repeats, .link].first { localProblem(in: $0) != nil }
    }

    func beginSaving() {
        isSaving = true
        failure = nil
    }

    /// Ends a save that failed and puts the error next to the field it is about.
    func saveFailed(_ error: any Error) {
        isSaving = false
        var field = Field.form
        if case DazeError.InvalidInput(_, let draftField) = error {
            switch draftField {
            case .time: field = .due
            case .repeat: field = .repeats
            case .url: field = .link
            default: break
            }
        }
        failure = (field, UserNotice(error, during: .saveReminder).message, draft)
    }
}
