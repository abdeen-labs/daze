import DazeFFI
import Testing

@testable import Daze

struct AccessRecordTests {
    @Test func anAllowedRequestCountsWhileEventKitStillSaysItNeverAsked() {
        let record = AccessRecord { .notDetermined }
        #expect(record.access == .notDetermined)
        record.allow()
        #expect(record.access == .full)
    }

    @Test func accessTakenAwayLaterIsGone() {
        let record = AccessRecord { .denied }
        record.allow()
        #expect(record.access == .denied)
    }
}
