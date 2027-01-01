import DazeFFI
import SwiftUI

/// Lists unresolved sync issues with controls to resolve each one.
struct ProblemsView: View {
    @Environment(AppModel.self) private var model

    let commands: SettingsCommands

    var body: some View {
        let problems = model.google.problems
        ScrollView {
            VStack(alignment: .leading, spacing: Theme.Space.l) {
                if problems.isEmpty {
                    EmptyPage("No sync issues", icon: .done).frame(minHeight: 360)
                } else {
                    Text("Resolve conflicts below to finish syncing.")
                        .foregroundStyle(.dazeMuted)
                        .fixedSize(horizontal: false, vertical: true)
                }
                ForEach(problems, id: \.id) { problem in
                    ProblemCard(
                        problem: problem,
                        calendar: model.calendar(id: problem.calendarId),
                        wording: ProblemWording(context: model.clock.context)
                    ) { decision in
                        Task { await model.google.settle(problem.id, with: commands, decision) }
                    }
                    .transition(.opacity)
                }
            }
            .padding(.horizontal, DazeFormStyle.margin)
            .padding(.bottom, Theme.Space.xxl)
            .frame(maxWidth: .infinity, alignment: .topLeading)
            .animation(.easeOut(duration: 0.2), value: problems.map(\.id))
        }
        .fadesScrollEdges()
    }
}

typealias ProblemDecision = @Sendable (EngineClient.Engine) throws -> Void

struct ProblemCard: View {
    let problem: ProblemView
    let calendar: CalendarView?
    let wording: ProblemWording
    let settle: (@escaping ProblemDecision) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: Theme.Space.l) {
            ProblemTitle(
                title: problem.title, calendar: calendar?.name, color: calendar?.color,
                isEvent: problem.eventId != nil)
            switch problem.kind {
            case .conflict(let fields):
                ConflictBody(id: problem.id, fields: fields, wording: wording, settle: settle)
            case .deleted(let fields):
                DeletedBody(id: problem.id, fields: fields, wording: wording, settle: settle)
            case .refused(let reason):
                RefusedBody(
                    id: problem.id, reason: reason, isEvent: problem.eventId != nil,
                    settle: settle)
            }
        }
        .padding(.vertical, Theme.Space.xl)
        .frame(maxWidth: .infinity, alignment: .leading)
        .overlay(alignment: .top) { Rectangle().fill(.dazeLine).frame(height: 1) }
        .accessibilityElement(children: .contain)
    }
}

private struct ProblemTitle: View {
    let title: String
    let calendar: String?
    let color: String?
    let isEvent: Bool

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: Theme.Space.m) {
            if let color { CalendarDot(hex: color) }
            VStack(alignment: .leading, spacing: Theme.Space.xxs) {
                Text(title.isEmpty ? String(localized: "Untitled") : title)
                    .font(Theme.Typeface.section)
                    .accessibilityAddTraits(.isHeader)
                if isEvent, let calendar {
                    Text(calendar).font(Theme.Typeface.note).foregroundStyle(.dazeMuted)
                }
            }
        }
        .fixedSize(horizontal: false, vertical: true)
    }
}

/// Card action row: split across leading/trailing on macOS, wrapping on iOS.
private struct ProblemActions<Leading: View, Trailing: View>: View {
    @ViewBuilder let leading: Leading
    @ViewBuilder let trailing: Trailing

    var body: some View {
        #if os(macOS)
            HStack {
                leading
                Spacer()
                trailing
            }
        #else
            WrappingLine(spacing: Theme.Space.m) {
                leading
                trailing
            }
        #endif
    }
}

// MARK: - Conflicts

private struct ConflictBody: View {
    @State private var choices: ConflictChoices

    let id: Int64
    let fields: [ConflictFieldView]
    let wording: ProblemWording
    let settle: (@escaping ProblemDecision) -> Void

    init(
        id: Int64, fields: [ConflictFieldView], wording: ProblemWording,
        settle: @escaping (@escaping ProblemDecision) -> Void
    ) {
        choices = ConflictChoices(fields: fields)
        self.id = id
        self.fields = fields
        self.wording = wording
        self.settle = settle
    }

    var body: some View {
        Text("Changed in both Daze and Google. Choose which version to keep.")
            .fixedSize(horizontal: false, vertical: true)
        ForEach(fields, id: \.field) { field in
            ConflictField(
                field: field, wording: wording, keepsMine: choices.keepsMine(field.field)
            ) { mine in
                choices.choose(mine: mine, for: field.field)
            }
        }
        ProblemActions {
            if fields.count > 1 {
                Button("All from Daze") { choices.chooseAll(mine: true) }
                    .buttonStyle(.dazeSecondary)
                Button("All from Google") { choices.chooseAll(mine: false) }
                    .buttonStyle(.dazeSecondary)
            }
        } trailing: {
            Button("Save choices") {
                guard let decision = choices.decision else { return }
                settle { [id] in try $0.resolveConflict(id: id, choices: decision) }
            }
            .buttonStyle(.dazePrimary)
            .disabled(choices.decision == nil)
        }
        // Reset selections if the conflict fields update while on screen.
        .onChange(of: fields) { choices = ConflictChoices(fields: fields) }
    }
}

private struct ConflictField: View {
    @Environment(\.dynamicTypeSize) private var typeSize

    let field: ConflictFieldView
    let wording: ProblemWording
    let keepsMine: Bool?
    let choose: (_ mine: Bool) -> Void

    var body: some View {
        let sides = wording.sides(of: field)
        VStack(alignment: .leading, spacing: Theme.Space.s) {
            Text(ProblemWording.label(field.field)).font(Theme.Typeface.strong)
            // Display side by side unless accessibility text sizes require stacking.
            let sideBySide =
                typeSize.isAccessibilitySize
                ? AnyLayout(VStackLayout(spacing: Theme.Space.m))
                : AnyLayout(HStackLayout(alignment: .top, spacing: Theme.Space.m))
            sideBySide {
                ChoiceTile(isChosen: keepsMine == true) {
                    choose(true)
                } content: {
                    ConflictSideView(origin: "In Daze", side: sides.mine)
                }
                ChoiceTile(isChosen: keepsMine == false) {
                    choose(false)
                } content: {
                    ConflictSideView(origin: "On Google", side: sides.theirs)
                }
            }
            .fixedSize(horizontal: false, vertical: true)
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel(Text(ProblemWording.label(field.field)))
    }
}

private struct ConflictSideView: View {
    let origin: LocalizedStringKey?
    let side: ConflictSide

    var body: some View {
        VStack(alignment: .leading, spacing: Theme.Space.xxs) {
            if let origin {
                Text(origin).font(Theme.Typeface.note).foregroundStyle(.dazeMuted)
            }
            if let color = side.color { CalendarDot(hex: color, size: 14) }
            ForEach(Array(side.lines.enumerated()), id: \.offset) { _, line in
                Text(line.text)
                    .fontWeight(line.isOnlyHere ? .semibold : nil)
                    .lineLimit(6)
                    .multilineTextAlignment(.leading)
            }
        }
    }
}

// MARK: - Deleted and refused

private struct DeletedBody: View {
    let id: Int64
    let fields: [ConflictFieldView]
    let wording: ProblemWording
    let settle: (@escaping ProblemDecision) -> Void

    var body: some View {
        Text("Deleted on Google after you edited it in Daze.")
            .fixedSize(horizontal: false, vertical: true)
        if !fields.isEmpty {
            Grid(alignment: .topLeading, horizontalSpacing: Theme.Space.l, verticalSpacing: Theme.Space.s) {
                ForEach(fields, id: \.field) { field in
                    GridRow {
                        Text(ProblemWording.label(field.field)).foregroundStyle(.dazeMuted)
                        ConflictSideView(origin: nil, side: wording.mine(of: field))
                    }
                }
            }
        }
        ProblemActions {
        } trailing: {
            Button("Keep deleted") {
                settle { [id] in try $0.resolveDeletedEvent(id: id, restore: false) }
            }
            .buttonStyle(.dazeSecondary)
            .help("Keep the event deleted")
            Button("Restore event") {
                settle { [id] in try $0.resolveDeletedEvent(id: id, restore: true) }
            }
            .buttonStyle(.dazeSecondary)
            .help("Recreate the event using your version")
        }
    }
}

private struct RefusedBody: View {
    @State private var asksToDiscard = false

    let id: Int64
    let reason: String
    let isEvent: Bool
    let settle: (@escaping ProblemDecision) -> Void

    var body: some View {
        Text("Sync failed. \(GoogleSentence.shown(reason))")
            .fixedSize(horizontal: false, vertical: true)
        ProblemActions {
        } trailing: {
            Button("Discard", role: .destructive) { asksToDiscard = true }
                .buttonStyle(.dazeSecondary)
            Button("Try again") { settle { [id] in try $0.retryChange(id: id) } }
                .buttonStyle(.dazeSecondary)
        }
        .question("Discard change?", isPresented: $asksToDiscard) {
            CommandButton("Discard", role: .destructive) {
                settle { [id] in try $0.discardChange(id: id) }
            }
            CommandButton("Cancel", role: .cancel) {}
        } message: {
            Text(
                isEvent
                    ? "Unsynced changes to this event will be lost."
                    : "Unsynced changes to this calendar will be lost."
            )
        }
    }
}
