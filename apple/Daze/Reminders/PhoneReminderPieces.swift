#if os(iOS)
    import DazeFFI
    import SwiftUI

    /// iOS bottom sheet displaying `ReminderCard`.
    struct PhoneReminderCard: View {
        @Environment(AppModel.self) private var model
        /// Retains the last reminder during sheet dismissal animation.
        @State private var last: ReminderView?

        var body: some View {
            if let reminder = model.reminders.openCard ?? last {
                ReminderCard(reminder: reminder)
                    .fitsSheet()
                    .floatingHost()
                    .presentationBackground(.dazeCard)
                    .onChange(of: model.reminders.openCard, initial: true) { _, open in
                        if let open { last = open }
                    }
            }
        }
    }

    extension PhoneCalendar {
        func open(_ reminder: ReminderView) {
            closeEvent()
            sheet = nil
            model.reminders.openCard = reminder
        }

        /// Navigates to the reminder's due date (if any) and opens its detail sheet.
        func show(_ reminder: ReminderView) {
            if let day = reminder.due?.day { go(to: day) }
            open(reminder)
        }

        func createReminder() {
            model.createReminder(
                on: position.dayForNewEvent(today: model.clock.today, in: model.clock.context))
        }
    }
#endif
