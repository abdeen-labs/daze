import DazeFFI
import Foundation
import SwiftUI
import Testing

@testable import Daze

struct EventDisplayTests {
    let context = DateContext.test()
    let day = Day(year: 2027, month: 1, day: 13)

    private func timed(_ start: Date, hours: Double) -> OccurrenceView {
        occurrence(start.ms, start.ms + Int64(hours * 3_600_000))
    }

    private func occurrence(
        _ start: Int64, _ end: Int64, allDay: AllDayDates? = nil,
        status: EventStatusView = .confirmed, isFree: Bool = false, rsvp: RsvpView? = nil
    ) -> OccurrenceView {
        OccurrenceView(
            id: "x", eventId: "x", seriesId: nil, key: "k", calendarId: "c", title: "", location: nil,
            color: "#1A73E8", startMs: start, endMs: end, allDay: allDay, isRecurring: false,
            isOverride: false, status: status, isFree: isFree, rsvp: rsvp, hasGuests: false,
            hasConference: false, hasNotes: false, canEdit: true)
    }

    @Test func anEventEndingAtMidnightStaysOnItsDay() {
        let event = timed(context.date(on: day, hour: 22), hours: 2)
        #expect(event.days(in: context) == day...day)
    }

    @Test func aLateEventIsALineAndALongOneIsABar() {
        let party = timed(context.date(on: day, hour: 21), hours: 5)
        #expect(party.days(in: context) == day...day + 1)
        #expect(LayoutItem(party, in: context).isBar == false)
        #expect(LayoutItem(party, in: context).days == day...day)
        let train = timed(context.date(on: day, hour: 21), hours: 26)
        #expect(LayoutItem(train, in: context).isBar)
        #expect(LayoutItem(train, in: context).days == day...day + 1)
    }

    @Test func allDayDatesComeFromTheEngineNotTheInstants() {
        let dates = AllDayDates(start: day.localDate, end: (day + 3).localDate)
        let event = occurrence(0, 0, allDay: dates)
        #expect(event.days(in: context) == day...day + 2)
        #expect(event.timeDescription(in: context) == "Jan 13\u{2009}–\u{2009}15")
    }

    @Test func treatments() {
        #expect(occurrence(0, 1).treatment == .normal)
        #expect(occurrence(0, 1, isFree: true).treatment == .free)
        #expect(occurrence(0, 1, status: .tentative, isFree: true).treatment == .tentative)
        #expect(occurrence(0, 1, rsvp: .needsAction).treatment == .tentative)
        #expect(occurrence(0, 1, status: .tentative, rsvp: .declined).treatment == .declined)
        #expect(occurrence(0, 1, status: .cancelled).treatment == .declined)
    }

    @Test func compactTimesFollowTheClockSetting() {
        let nine = context.date(on: day, hour: 9).ms
        #expect(context.compactTime(ms: nine).replacing("\u{202F}", with: " ") == "9 AM")
        #expect(
            context.compactTime(ms: nine + 1_800_000).replacing("\u{202F}", with: " ") == "9:30 AM")
        #expect(DateContext.test(locale: "de_DE").compactTime(ms: nine) == "09:00")
    }

    /// The offered colors, which have tuned values, and others, which are derived.
    @Test(
        arguments: CalendarColor.palette.map(\.hex) + [
            "#E67C73", "#000000", "#FFFFFF", "#808080", "#00FF00", "#0000FF", "#FFFF00", "nonsense",
        ])
    func textKeepsItsContrast(hex: String) {
        for dark in [false, true] {
            for increased in [false, true] {
                let palette = EventPalette(hex: hex, dark: dark, increasedContrast: increased)
                let ratio = increased ? 7.0 : 4.5
                #expect(palette.text.contrast(with: palette.fill) >= ratio)
                #expect(palette.text.contrast(with: palette.stripe) >= ratio)
                #expect(palette.detail.contrast(with: palette.fill) >= 4.5)
                #expect(palette.detail.contrast(with: palette.stripe) >= 4.5)
                #expect(palette.onMark.contrast(with: palette.mark) >= 3)
                #expect(palette.selectedText.contrast(with: palette.selectedFill) >= ratio)
            }
        }
    }

    /// A calendar the app made is drawn in its tuned color, not a derived one.
    @Test func everyOfferedColorIsTuned() {
        for color in CalendarColor.palette {
            #expect(CalendarSwatch.named(color.hex.lowercased()) != nil, "\(color.hex)")
        }
    }

    @Test(arguments: [ColorScheme.light, .dark])
    func theAccentIsReadable(scheme: ColorScheme) {
        var environment = EnvironmentValues()
        environment.colorScheme = scheme
        func rgb(_ color: Color) -> RGB {
            let parts = color.resolve(in: environment)
            return RGB(
                red: Double(parts.red), green: Double(parts.green), blue: Double(parts.blue))
        }
        let window: RGB = scheme == .dark ? RGB(hex: "#1E1E1E") : .white
        let ink = rgb(.dazeAccentInk)
        let wash = DayWash(kind: .selected).resolve(in: environment).resolve(in: environment)
        let selectedDay = window.mixed(with: ink, Double(wash.opacity))
        #expect(RGB.white.contrast(with: rgb(.dazeAccent)) >= 4.5)
        #expect(ink.contrast(with: window) >= 4.5)
        #expect(ink.contrast(with: selectedDay) >= 4.5)
    }
}
