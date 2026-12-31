import SwiftUI

/// Tracks the editor field to scroll into view on validation errors. Increments a counter on
/// each request so repeated save attempts still re-scroll to the same invalid field.
nonisolated struct ProblemReveal<Field: Hashable & Sendable>: Equatable, Sendable {
    private(set) var field: Field?
    private var requests = 0

    mutating func show(_ field: Field) {
        self.field = field
        requests += 1
    }
}

private nonisolated struct ProblemPlace<Field: Hashable & Sendable>: Hashable, Sendable {
    let field: Field
}

extension View {
    /// Registers the scroll anchor for `field` and its associated validation message.
    func showsProblem(of field: some Hashable & Sendable) -> some View {
        // Expanded background anchor so scrolling leaves breathing room around the field.
        background {
            Color.clear.padding(-Theme.Space.m).id(ProblemPlace(field: field))
        }
    }

    /// Scrolls an enclosing scroll view to the requested invalid field when `reveal` updates.
    /// Fields already visible remain in place.
    func reveals<Field>(_ reveal: ProblemReveal<Field>) -> some View {
        ScrollViewReader { proxy in
            onChange(of: reveal) {
                guard let field = reveal.field else { return }
                Theme.Motion.run(Theme.Motion.page) { proxy.scrollTo(ProblemPlace(field: field)) }
            }
        }
    }
}
