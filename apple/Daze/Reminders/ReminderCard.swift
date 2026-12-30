import DazeFFI
import SwiftUI

/// Everything Daze shows about one reminder: its state, dates, link, list, and notes.
struct ReminderCard: View {
    @Environment(AppModel.self) private var model
    #if os(macOS)
        @State private var contentHeight: CGFloat = 120
    #endif

    let reminder: ReminderView

    var body: some View {
        Group {
            #if os(macOS)
                ScrollView {
                    content.onGeometryChange(for: CGFloat.self, of: \.size.height) {
                        contentHeight = $0
                    }
                }
                .scrollBounceBehavior(.basedOnSize)
                .frame(maxHeight: min(contentHeight, Theme.Card.maxHeight))
            #else
                // On iOS the enclosing sheet provides scrolling.
                content
            #endif
        }
        .background(.dazeCard)
    }

    private var content: some View {
        ReminderDetails(reminder: reminder, font: Theme.Typeface.cardTitle)
            .padding(Theme.Card.padding)
            .frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// The content of the card, which the agenda shows in place.
struct ReminderDetails: View {
    private struct LoadID: Equatable {
        let reminder: ReminderView
        let revision: Int
    }

    @Environment(AppModel.self) private var model
    @State private var detail: ReminderDetail?
    @State private var failure: String?

    let reminder: ReminderView
    let font: Font

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            header
            if let detail {
                rows(detail)
            } else {
                Text(failure ?? " ").fixedSize(horizontal: false, vertical: true)
            }
        }
        .foregroundStyle(.dazeInk)
        .opensEventLinks()
        .task(id: LoadID(reminder: reminder, revision: model.reminders.revision)) { await load() }
    }

    private func load() async {
        do {
            let loaded = try await model.reminders.detail(of: reminder)
            guard !Task.isCancelled else { return }
            (detail, failure) = (loaded, nil)
        } catch {
            guard !Task.isCancelled else { return }
            failure = UserNotice(error, during: .openReminder).message
        }
    }

    private var header: some View {
        TimelineView(.everyMinute) { timeline in
            let look = ReminderLook(reminder, in: model, at: timeline.date)
            HStack(alignment: .top, spacing: 11) {
                Button {
                    model.reminders.toggle(reminder)
                } label: {
                    ReminderCheck(
                        hex: reminder.color, isOn: look.isDone, size: Theme.Reminder.listCheck + 3)
                        .contentShape(.circle.inset(by: -10))
                }
                .buttonStyle(.plain)
                .disabled(!reminder.canEdit)
                .padding(.top, 6)
                .accessibilityLabel("Completed")
                .accessibilityValue(look.isDone ? Text("On") : Text("Off"))
                .accessibilityAddTraits(.isToggle)
                VStack(alignment: .leading, spacing: Theme.Space.xs) {
                    Text(reminder.displayTitle)
                        .font(font)
                        .strikethrough(look.isDone)
                        .foregroundStyle(look.isDone ? .dazeMuted : .dazeInk)
                        .fixedSize(horizontal: false, vertical: true)
                        .textSelection(.enabled)
                        .accessibilityAddTraits(.isHeader)
                    due(look)
                }
                Spacer(minLength: 0)
                if reminder.canEdit {
                    ActionMenu(style: DazeButtonStyle(kind: .quiet, isIcon: true)) {
                        Label("Reminder options", icon: .more)
                    } rows: {
                        CommandButton("Edit", icon: .pencil) { model.edit(reminder) }
                        CommandButton("Delete", icon: .trash, role: .destructive) {
                            model.delete(reminder)
                        }
                    }
                    .padding(.top, -4)
                    .padding(.trailing, -8)
                }
            }
        }
    }

    private func due(_ look: ReminderLook) -> some View {
        let due = reminder.dueWording(today: model.clock.today, in: model.clock.context)
        return Group {
            if let due, look.isOverdue {
                Text("\(due) · Overdue", comment: "Due date of a late reminder, as in “Yesterday, 9:00 AM · Overdue”.")
                    .foregroundStyle(.dazeDanger)
            } else {
                Text(due ?? String(localized: "No due date")).foregroundStyle(.dazeMuted)
            }
        }
        .font(Theme.Typeface.text(14, .medium))
        .monospacedDigit()
        .fixedSize(horizontal: false, vertical: true)
    }

    private func rows(_ detail: ReminderDetail) -> some View {
        let context = model.clock.context
        return VStack(alignment: .leading, spacing: 11) {
            if let start = reminder.due?.day, let repeats = detail.repeat.wording(from: start, in: context) {
                DetailRow("Repeats", icon: .repeat) { Text(repeats) }
            }
            if reminder.priority != .none {
                DetailRow("Priority", icon: .tag) { Text(reminder.priority.sentence) }
            }
            if let url = WebLink.url(detail.url) {
                DetailRow("Link", icon: .link) {
                    Link(WebLink.displayName(url), destination: url)
                        .underline()
                        .help(url.absoluteString)
                }
            }
            if let list = model.reminders.list(id: reminder.listId) {
                DetailRow("List", icon: .list) { Text(list.title) }
            }
            if let completed = detail.completedMs {
                DetailRow("Completed", icon: .done) {
                    Text(context.format(
                        context.day(atMs: completed),
                        context.style.weekday(.abbreviated).month(.abbreviated).day()))
                }
            }
            if let notes = detail.notes, !notes.isEmpty {
                DetailRow("Notes", icon: .notes) {
                    Text(WebLink.linked(notes)).textSelection(.enabled)
                }
            }
        }
    }
}
