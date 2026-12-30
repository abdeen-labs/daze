import Foundation

/// A setting that shows a change at once, while the engine is still saving it.
///
/// The engine reports a change a moment after it is made. Without this, a control would jump
/// back to its old value in between, and a quick second change could be undone by the report
/// of the first.
@Observable
final class OptimisticValue<Value: Equatable & Sendable> {
    /// What to show.
    private(set) var value: Value
    @ObservationIgnored private var reported: Value
    @ObservationIgnored private var writes = 0

    init(_ value: Value) {
        self.value = value
        reported = value
    }

    /// Takes the engine's current value. While a change is being saved it is only remembered.
    func receive(_ value: Value) {
        reported = value
        if writes == 0, self.value != value { self.value = value }
    }

    /// Shows `newValue`, saves it with `write`, and goes back to the engine's value if that
    /// fails.
    @discardableResult
    func change(to newValue: Value, _ write: () async -> Bool) async -> Bool {
        guard newValue != value else { return true }
        value = newValue
        writes += 1
        let saved = await write()
        writes -= 1
        if !saved, writes == 0 { value = reported }
        return saved
    }
}
