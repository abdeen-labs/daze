#if os(iOS)
    import SwiftUI

    /// The week above day view. Tapping a day shows it, and a swipe moves by a week.
    struct PhoneWeekStrip: View {
        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone
        @Environment(\.verticalSizeClass) private var height

        /// Snapshot of the shown day, preserved while day view transitions out.
        let day: Day

        var body: some View {
            Pages(travel: phone.weekTravel, keepsNeighbors: true) { offset in
                WeekStrip(
                    day: Binding { day + 7 * offset } set: { phone.move(to: $0) },
                    context: model.clock.context, today: model.clock.today,
                    isShort: height == .compact)
                    // Inside the page, so a swiped week slides to the edge of the screen.
                    .padding(.horizontal, Theme.Space.l)
            }
            .swipesPages(of: phone.weekTravel) { phone.move(to: day + 7 * $0) }
            .motion(Theme.Motion.page, value: phone.weekTravel.page)
            .padding(.bottom, Theme.Space.m)
        }
    }
#endif
