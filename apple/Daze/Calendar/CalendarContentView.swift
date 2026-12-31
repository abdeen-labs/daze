#if os(macOS)
    import SwiftUI

    /// The content area: the view for the current mode.
    struct CalendarContentView: View {
        @Environment(AppModel.self) private var model

        var body: some View {
            let isMonth = model.viewMode == .month
            ZStack {
                if isMonth {
                    MonthView(top: model.visibleDays.lowerBound, month: model.periodDays)
                        .transition(ZoomTransition(travel: model.travel))
                } else {
                    // One view for both, so switching between them keeps the scroll position.
                    TimeGridView(days: model.visibleDays, isWeek: model.viewMode == .week)
                        .transition(ZoomTransition(travel: model.travel))
                }
            }
            .modifier(PinchScale())
            .clipped()
            .motion(Theme.Motion.page, value: isMonth)
        }
    }
#endif
