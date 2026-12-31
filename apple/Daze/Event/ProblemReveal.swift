import SwiftUI

/// Which field of an editor to scroll to. A form asks each time a save turns up a problem, so
/// saving again without fixing it scrolls back to it.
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
    /// Marks where the problem of `field` is shown, together with the control it is about.
    func showsProblem(of field: some Hashable & Sendable) -> some View {
        // Behind the view and a little larger, so scrolling to it leaves a margin.
        background {
            Color.clear.padding(-Theme.Space.m).id(ProblemPlace(field: field))
        }
    }

    /// Scrolls the scroll view in this view to a problem when the form asks for it. One that is
    /// already in sight stays where it is.
    func reveals<Field>(_ reveal: ProblemReveal<Field>) -> some View {
        ScrollViewReader { proxy in
            onChange(of: reveal) {
                guard let field = reveal.field else { return }
                Theme.Motion.run(Theme.Motion.page) { proxy.scrollTo(ProblemPlace(field: field)) }
            }
        }
    }
}
