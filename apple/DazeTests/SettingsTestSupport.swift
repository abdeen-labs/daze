import DazeFFI
import Foundation

@testable import Daze

/// The real engine, open on a database that is deleted with this object.
@MainActor
final class TemporaryEngine {
    let engine: DazeEngine
    let client: EngineClient
    private let database: RealEngine

    init() throws {
        database = try RealEngine()
        let engine = try database.open()
        self.engine = engine
        client = EngineClient { engine }
    }
}

nonisolated extension AlertRuleView {
    static func test(
        id: String = "", name: String = "", calendars: [String]? = nil,
        _ conditions: [ConditionView] = [], action: RuleActionView = .add,
        alerts: [AlertSpecView] = [.before(minutes: 120)]
    ) -> AlertRuleView {
        AlertRuleView(
            id: id, name: name, enabled: true, calendarIds: calendars, conditions: conditions,
            action: action, alerts: alerts)
    }
}

nonisolated extension Locale {
    static let us = Locale(identifier: "en_US")
}

extension String {
    /// Times are formatted with a narrow no-break space before AM and PM.
    nonisolated var plainSpaces: String {
        replacing("\u{202F}", with: " ")
    }
}
