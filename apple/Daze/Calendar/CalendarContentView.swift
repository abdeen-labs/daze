#if os(macOS)
    import SwiftUI

    /// The content area: the view for the current mode.
    struct CalendarContentView: View {
        @Environment(AppModel.self) private var model

        var body: some View {
            switch model.viewMode {
            case .month: MonthView()
            // One view for both, so switching between them keeps the scroll position.
            case .week, .day: TimeGridView()
            }
        }
    }
#endif
