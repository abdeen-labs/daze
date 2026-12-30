import DazeFFI
import SwiftUI

/// Asks which occurrences of a repeating event a change applies to.
///
/// A view that needs the answer owns one of these, attaches `.editScopePrompt(prompter)`,
/// and awaits `scope(for:title:isRecurring:)`. The main window's is `AppModel.scopePrompter`.
/// A sheet must own its own, because a dialog can't appear on the window beneath a sheet.
@Observable
final class EditScopePrompter {
    enum Change: Sendable {
        case save, move, delete, reply
    }

    fileprivate struct Request {
        let id = UUID()
        let change: Change
        let title: String
        /// Empty when this only confirms deleting an event that doesn't repeat.
        let scopes: [EditScope]
    }

    fileprivate var request: Request?
    @ObservationIgnored private var answer: CheckedContinuation<EditScope?, Never>?

    /// Returns the scope to pass to the engine, or nil when the person cancels.
    ///
    /// An event that doesn't repeat gets `.allEvents` at once, except that deleting asks for
    /// confirmation because it can't be undone. `scopes` narrows the choices: changing the
    /// repeat rule itself, for example, can't apply to one occurrence.
    func scope(
        for change: Change, title: String, isRecurring: Bool,
        scopes: [EditScope] = [.thisEvent, .thisAndFollowing, .allEvents]
    ) async -> EditScope? {
        guard isRecurring || change == .delete else { return .allEvents }
        respond(nil)
        return await withCheckedContinuation { continuation in
            answer = continuation
            request = Request(change: change, title: title, scopes: isRecurring ? scopes : [])
        }
    }

    /// The scopes a question on screen offers.
    var offered: [EditScope]? { request?.scopes }

    func respond(_ scope: EditScope?) {
        request = nil
        answer?.resume(returning: scope)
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
    func editScopePrompt(_ prompter: EditScopePrompter) -> some View {
        modifier(EditScopePromptModifier(prompter: prompter))
    }
}

private struct EditScopePromptModifier: ViewModifier {
    let prompter: EditScopePrompter

    func body(content: Content) -> some View {
        let request = prompter.request
        content.confirmationDialog(
            request.map(Self.title) ?? Text(verbatim: ""),
            isPresented: Binding(
                get: { prompter.request != nil },
                set: { if !$0 { prompter.dismissed(prompter.request?.id) } }),
            // The iPhone leaves it out otherwise, and it is what names the event.
            titleVisibility: .visible,
            presenting: request
        ) { request in
            let role: ButtonRole? = request.change == .delete ? .destructive : nil
            if request.scopes.isEmpty {
                Button("Delete Event", role: role) { prompter.respond(.allEvents) }
            }
            ForEach(request.scopes, id: \.self) { scope in
                Button(Self.label(scope), role: role) { prompter.respond(scope) }
            }
            Button("Cancel", role: .cancel) { prompter.respond(nil) }
        } message: { request in
            if request.scopes.isEmpty {
                Text("You can’t undo this.")
            } else if request.change == .delete {
                Text("This event repeats. Choose which events to delete. You can’t undo this.")
            } else if request.change == .reply {
                Text("This event repeats. Choose which events your reply is for.")
            } else {
                Text("This event repeats. Choose which events to change.")
            }
        }
    }

    private static func title(_ request: EditScopePrompter.Request) -> Text {
        switch request.change {
        case .delete: Text("Delete “\(request.title)”?")
        case .move: Text("Move “\(request.title)”?")
        case .reply: Text("Reply to “\(request.title)”?")
        case .save: Text("Save changes to “\(request.title)”?")
        }
    }

    private static func label(_ scope: EditScope) -> LocalizedStringKey {
        switch scope {
        case .thisEvent: "This Event"
        case .thisAndFollowing: "This and Following Events"
        case .allEvents: "All Events"
        }
    }
}
