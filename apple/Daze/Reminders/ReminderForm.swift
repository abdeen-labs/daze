import DazeFFI
import Foundation

/// Editable form state for creating or updating a reminder.
///
/// Unchanged fields are preserved verbatim in `draft` so the engine only writes modified fields.
@Observable
final class ReminderForm: RepeatEditing, Identifiable {
    nonisolated enum Field: Hashable, Sendable {
        case due, repeats, link
        /// Form-level error banner not tied to a specific field.
        case form
    }

    let original: ReminderDraft
    let context: DateContext
    private let today: Day
    /// Editable target lists. Existing reminders cannot move across accounts.
    let lists: [ReminderListView]
    let originalRepeat: RepeatState
    let originalStartDay: Day

    var title: String
    var notes: String
    var link: String
    var listID: String
    var priority: ReminderPriorityView
    private(set) var day: Day?
    /// Minutes after midnight, or nil for date-only reminders.
    private(set) var minute: Int?
    var repeats: RepeatState

    private(set) var isSaving = false
    private var showsProblems = false
    private(set) var reveal = ProblemReveal<Field>()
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

    /// Clearing the due date also clears the due time and recurrence.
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

    /// Matches Apple Reminders, which requires a non-empty title.
    var canSave: Bool {
        !isSaving && !title.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    func problem(in field: Field) -> String? {
        // Keep the save error visible until the draft changes.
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

    /// Validates the form before saving; returns the first invalid field, if any.
    func checkForSaving() -> Field? {
        showsProblems = true
        let invalid = [Field.repeats, .link].first { localProblem(in: $0) != nil }
        if let invalid { reveal.show(invalid) }
        return invalid
    }

    func beginSaving() {
        isSaving = true
        failure = nil
    }

    /// Records a save failure and attaches the error message to the relevant field.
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
        reveal.show(field)
    }
}
