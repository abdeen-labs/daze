import DazeFFI
import SwiftUI

/// Asks what a change to an event needs to know first: which occurrences of a repeating event
/// it applies to, and whether to email the other people on it.
///
/// A view that needs the answer owns one of these, attaches `.editPrompt(prompter)`, and awaits
/// `approval(for:title:isRecurring:scopes:notice:)`. The main window's is `AppModel.prompter`.
/// A sheet must own its own, because a dialog can't appear on the window beneath a sheet.
@Observable
final class EditPrompter {
    enum Change: Sendable {
        case save, move, delete, reply, copy
    }

    /// An answer that a dialog offers.
    enum Answer: Hashable, Sendable {
        case scope(EditScope)
        case proceed(emailing: Bool)
        case copy(replacing: Bool)
    }

    /// What the user agreed to.
    struct Approval: Equatable, Sendable {
        let scope: EditScope
        let notifiesGuests: Bool
    }

    fileprivate struct Request {
        let id = UUID()
        let change: Change
        let title: String
        /// Who hears of the change. Nil when nobody does, and while asking for the scope.
        let notice: NoticeView?
        let answers: [Answer]
    }

    fileprivate var request: Request?
    @ObservationIgnored private var answer: CheckedContinuation<Answer?, Never>?

    /// Asks everything a save, move, or deletion needs. Returns nil when canceled.
    ///
    /// `notice` tells who hears of the change in the chosen scope. Nobody is emailed unless the
    /// user chooses it here. Deleting always asks for confirmation, because it can't be undone.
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

    /// Returns the scope to pass to the engine, or nil when canceled. An event that doesn't
    /// repeat gets `.allEvents` at once. `scopes` narrows the choices: changing the repeat rule
    /// itself, for example, can't apply to one occurrence.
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

    /// Asks whether the user's own copy of an invitation replaces it. Returns nil when canceled.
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

    /// The answers that the question on screen offers, apart from canceling.
    var offered: [Answer]? { request?.answers }

    func respond(_ choice: Answer?) {
        request = nil
        answer?.resume(returning: choice)
        answer = nil
    }

    /// The dialog went away. A button's own answer may still be on its way in this same
    /// turn of the run loop, so wait for it before treating this as a cancel.
    fileprivate func dismissed(_ id: UUID?) {
        Task {
            if request?.id == id { respond(nil) }
        }
    }
}

extension View {
    /// Shows `prompter`'s question on this view.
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
                : Text("Email the organizer about “\(title)”?")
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

    /// What the other people on the event get to know.
    private func effect(of notice: NoticeView) -> Text? {
        switch (change, notice.audience, notice.isOptional) {
        case (.copy, _, true):
            Text("You can change the copy without anyone knowing. Replacing the invitation declines it without an email.")
        case (.copy, _, false):
            Text("You can change the copy without anyone knowing. Replacing the invitation declines it, and iCloud tells the organizer.")
        case (.delete, .guests, true):
            Text("Guests who use Google Calendar see this even without an email. This cannot be undone.")
        case (.delete, .organizer, true):
            Text("Deleting an invitation declines it. This cannot be undone.")
        case (.delete, .guests, false):
            Text("iCloud tells the guests. This cannot be undone.")
        case (.delete, .organizer, false):
            Text("Deleting an invitation declines it, and iCloud tells the organizer. This cannot be undone.")
        case (_, .guests, true):
            Text("Guests who use Google Calendar see the change even without an email.")
        case (_, .organizer, true): nil
        case (_, .guests, false): Text("iCloud tells the guests.")
        case (_, .organizer, false): Text("iCloud tells the organizer.")
        }
    }

    fileprivate func label(_ answer: EditPrompter.Answer) -> LocalizedStringKey {
        switch answer {
        case .scope(.thisEvent): "This event"
        case .scope(.thisAndFollowing): "This and following events"
        case .scope(.allEvents): "All events"
        case .copy(replacing: false): "Keep both"
        case .copy(replacing: true): "Replace the invitation"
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
