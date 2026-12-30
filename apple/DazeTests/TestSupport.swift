import DazeFFI
import Foundation

@testable import Daze

nonisolated extension DateContext {
    static func test(
        _ zone: String = "America/New_York", locale: String = "en_US", firstWeekday: Int = 1
    ) -> DateContext {
        DateContext(
            timeZone: TimeZone(identifier: zone)!, locale: Locale(identifier: locale),
            firstWeekday: firstWeekday)
    }
}

extension AppModel {
    /// A started model over sample data, fixed at 9:00 on January 13, 2027 in New York.
    static func started(engine: SampleEngine? = nil) async -> AppModel {
        let context = DateContext.test()
        let now = context.date(on: Day(year: 2027, month: 1, day: 13), hour: 9)
        let engine = engine ?? SampleEngine(today: now, context: context)
        let defaults = UserDefaults(suiteName: "dev.abdeen.calendar.tests")!
        defaults.removePersistentDomain(forName: "dev.abdeen.calendar.tests")
        let model = AppModel(
            engine: EngineClient { engine }, clock: SystemClock(now: now, context: context),
            defaults: defaults)
        await model.start()
        return model
    }

    /// Waits for the reload that follows a command.
    func wait(until condition: (AppModel) -> Bool) async -> Bool {
        for _ in 0..<200 {
            if condition(self) { return true }
            try? await Task.sleep(for: .milliseconds(10))
        }
        return false
    }
}
