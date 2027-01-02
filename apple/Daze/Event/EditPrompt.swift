import DazeFFI
import SwiftUI

/// Coordinates pre-mutation confirmation dialogs for events: recurrence scope and attendee
/// email notification.
///
/// Views that initiate event edits own an `EditPrompter`, attach `.editPrompt(prompter)`, and
/// await `approval(for:title:isRecurring:scopes:notice:)`. The main window uses
/// `AppModel.prompter`; sheets must own their own instance because alerts cannot present on
/// the window behind a sheet.
@Observable
final class EditPrompter {
    enum Change: Sendable {
        case save, move, delete, reply, copy
    }

    /// Option presented by an edit prompt dialog.
    enum Answer: Hashable, Sendable {
        case scope(EditScope)
        case proceed(emailing: Bool)
        case copy(replacing: Bool)
    }

    /// Confirmed edit scope and notification preference.
    struct Approval: Equatable, Sendable {
        let scope: EditScope
        let notifiesGuests: Bool
    }

    fileprivate struct Request {
        let id = UUID()
        let change: Change
        let title: String
        /// Notification audience for the change, or nil when no one is notified or while prompting
        /// for scope.
        let notice: NoticeView?
        let answers: [Answer]
    }

    fileprivate var request: Request?
    @ObservationIgnored private var answer: CheckedContinuation<Answer?, Never>?

    /// Prompts for scope and notification preferences before a save, move, or deletion. Returns
    /// nil when canceled.
    ///
    /// `notice` returns the notification audience for the chosen scope. Emails are sent only when
    /// the user selects an email option. Deletions always require confirmation because they cannot
    /// be undone.
    func approval(
        for change: Change, title: String, isRecurring: Bool,
        scopes: [EditScope] = [.thisEvent, .thisAndFollowing, .allEvents],
        notice: (EditScope) async throws -> NoticeView?
    ) async rethrows -> Approval? {
        guard
            let scope = await scope(
                for: change, title: title, isRecurring: isRecurring, scopes: scopes)
        else { return nil }
        let notice = try await notice(scope)
        let isConfirmed = isRecurring || change != .delete
        if notice == nil, isConfirmed { return Approval(scope: scope, notifiesGuests: false) }
        let answers: [Answer] =
            [.proceed(emailing: false)]
            + (notice?.isOptional == true ? [.proceed(emailing: true)] : [])
        guard
            case .proceed(let emailing) = await ask(
                change, title: title, notice: notice, answers: answers)
        else { return nil }
        return Approval(scope: scope, notifiesGuests: emailing)
    }

    /// Prompts for an edit scope for recurring events, returning nil when canceled. Non-recurring
    /// events return `.allEvents` immediately. `scopes` restricts the available options (for
    /// example, changing the recurrence rule cannot apply to a single occurrence).
    func scope(
        for change: Change, title: String, isRecurring: Bool,
        scopes: [EditScope] = [.thisEvent, .thisAndFollowing, .allEvents]
    ) async -> EditScope? {
        guard isRecurring else { return .allEvents }
        guard
            case .scope(let scope) = await ask(
                change, title: title, notice: nil, answers: scopes.map(Answer.scope))
        else { return nil }
        return scope
    }

    /// Prompts whether a guest-free copy should replace the original invitation. Returns nil when
    /// canceled.
    func replacesInvitation(title: String, notice: NoticeView) async -> Bool? {
        guard
            case .copy(let replacing) = await ask(
                .copy, title: title, notice: notice,
                answers: [.copy(replacing: false), .copy(replacing: true)])
        else { return nil }
        return replacing
    }

    private func ask(
        _ change: Change, title: String, notice: NoticeView?, answers: [Answer]
    ) async -> Answer? {
        respond(nil)
        return await withCheckedContinuation { continuation in
            answer = continuation
            request = Request(change: change, title: title, notice: notice, answers: answers)
        }
    }

    /// Options currently presented by the active dialog, excluding Cancel.
    var offered: [Answer]? { request?.answers }

    func respond(_ choice: Answer?) {
        request = nil
        answer?.resume(returning: choice)
        answer = nil
    }

    /// Handles dialog dismissal. Defers cancellation by one task hop so a button action in the
    /// same run-loop turn can deliver its answer first.
    fileprivate func dismissed(_ id: UUID?) {
        Task {
            if request?.id == id { respond(nil) }
        }
    }
}

extension View {
    /// Presents confirmation dialogs driven by `prompter` on this view.
    func editPrompt(_ prompter: EditPrompter) -> some View {
        modifier(EditPromptModifier(prompter: prompter))
    }
}

private struct EditPromptModifier: ViewModifier {
    let prompter: EditPrompter

    func body(content: Content) -> some View {
        content.question(
            { $0.question },
            presenting: Binding(
                get: { prompter.request },
                set: { if $0 == nil { prompter.dismissed(prompter.request?.id) } })
        ) { request in
            let role: ButtonRole? = request.change == .delete ? .destructive : nil
            ForEach(request.answers, id: \.self) { answer in
                CommandButton(request.label(answer), role: role) { prompter.respond(answer) }
            }
            CommandButton("Cancel", role: .cancel) { prompter.respond(nil) }
        } message: { request in
            request.message
        }
    }
}

extension EditPrompter.Request {
    fileprivate var question: Text {
        switch (change, notice) {
        case (.delete, _): Text("Delete “\(title)”?")
        case (.reply, _): Text("Reply to “\(title)”?")
        case (.copy, _): Text("Copy “\(title)” without guests?")
        case (.save, let notice?) where notice.isOptional,
            (.move, let notice?) where notice.isOptional:
            notice.audience == .guests
                ? Text("Email guests about “\(title)”?")
                : Text("Email organizer about “\(title)”?")
        case (.move, _): Text("Move “\(title)”?")
        case (.save, _): Text("Save changes to “\(title)”?")
        }
    }

    fileprivate var message: Text? {
        if let notice { return effect(of: notice) }
        guard case .scope? = answers.first else { return Text("This cannot be undone.") }
        return switch change {
        case .delete: Text("This event repeats. This cannot be undone.")
        case .reply: Text("This event repeats. Apply reply to:")
        case .copy: Text("This event repeats. Copy:")
        case .save, .move: Text("This event repeats. Apply changes to:")
        }
    }

    /// Explanatory message describing who is notified by the change.
    private func effect(of notice: NoticeView) -> Text? {
        switch (change, notice.audience, notice.isOptional) {
        case (.copy, _, true):
            Text("Edits to the copy don’t notify guests. Replacing the invitation declines it without sending an email.")
        case (.copy, _, false):
            Text("Edits to the copy don’t notify guests. Replacing the invitation declines it, and iCloud notifies the organizer.")
        case (.delete, .guests, true):
            Text("Guests using Google Calendar still see the deletion without an email. This cannot be undone.")
        case (.delete, .organizer, true):
            Text("Deleting an invitation declines it. This cannot be undone.")
        case (.delete, .guests, false):
            Text("iCloud notifies guests. This cannot be undone.")
        case (.delete, .organizer, false):
            Text("Deleting an invitation declines it, and iCloud notifies the organizer. This cannot be undone.")
        case (_, .guests, true):
            Text("Guests using Google Calendar still see the change without an email.")
        case (_, .organizer, true): nil
        case (_, .guests, false): Text("iCloud notifies guests.")
        case (_, .organizer, false): Text("iCloud notifies the organizer.")
        }
    }

    fileprivate func label(_ answer: EditPrompter.Answer) -> LocalizedStringKey {
        switch answer {
        case .scope(.thisEvent): "This event"
        case .scope(.thisAndFollowing): "This and following events"
        case .scope(.allEvents): "All events"
        case .copy(replacing: false): "Keep both"
        case .copy(replacing: true): "Replace invitation"
        case .proceed(let emailing): proceedLabel(emailing: emailing)
        }
    }

    private func proceedLabel(emailing: Bool) -> LocalizedStringKey {
        let isOptional = notice?.isOptional == true
        let toGuests = notice?.audience == .guests
        return switch (change, emailing) {
        case (.delete, true): toGuests ? "Delete and email guests" : "Delete and email organizer"
        case (.delete, false): isOptional ? "Delete without emailing" : "Delete event"
        case (.move, true): toGuests ? "Move and email guests" : "Move and email organizer"
        case (.move, false): isOptional ? "Move without emailing" : "Move"
        case (_, true): toGuests ? "Save and email guests" : "Save and email organizer"
        case (_, false): isOptional ? "Save without emailing" : "Save"
        }
    }
}
