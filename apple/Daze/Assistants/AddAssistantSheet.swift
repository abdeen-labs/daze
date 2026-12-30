#if os(macOS)
    import DazeFFI
    import SwiftUI

    /// Adds an assistant and then shows how to connect it. Daze never changes another app's
    /// settings, so the user copies the text.
    struct AddAssistantSheet: View {
        @Environment(\.dismiss) private var dismiss
        @State private var model: AddAssistantModel

        init(model: AddAssistantModel) {
            self.model = model
        }

        var body: some View {
            VStack(alignment: .leading, spacing: Theme.Space.xl) {
                Text(model.setup == nil ? "Add assistant" : "Connect \(model.name)")
                    .font(Theme.Typeface.page)
                    .accessibilityAddTraits(.isHeader)
                if let setup = model.setup {
                    ConnectSteps(kind: model.kind, setup: setup)
                    HStack {
                        Spacer()
                        Button("Done") { dismiss() }
                            .buttonStyle(.dazePrimary)
                            .keyboardShortcut(.defaultAction)
                    }
                } else {
                    AssistantFields(model: model) { Task { await model.add() } }
                    SheetActions(
                        confirm: "Continue", isWorking: model.isWorking, canConfirm: model.canAdd,
                        cancel: { dismiss() }, action: { Task { await model.add() } })
                }
            }
            .padding(Theme.Space.xxl)
            .frame(width: 560)
            // The text can't be shown again, so a stray click must not close it.
            .interactiveDismissDisabled(model.isWorking || model.setup != nil)
        }
    }

    private struct AssistantFields: View {
        @Bindable var model: AddAssistantModel
        let submit: () -> Void

        var body: some View {
            if let obstacle = model.obstacle {
                SettingsWarning(message: Text(message(for: obstacle)))
            }
            SegmentedChoice(
                label: "App", selection: $model.kind,
                choices: AddAssistantModel.Kind.allCases, fillsWidth: true
            ) {
                switch $0 {
                case .claudeDesktop: Text(verbatim: "Claude Desktop")
                case .claudeCode: Text(verbatim: "Claude Code")
                case .other: Text("Other")
                }
            }
            LabeledTextField("Name", text: $model.name, prompt: Text("The assistant’s name"))
                .onSubmit(submit)
            VStack(spacing: Theme.Space.m) {
                AccessTile(
                    title: AssistantWording.name(of: .view),
                    detail: "Reads events and finds free time.", isChosen: model.access == .view
                ) { model.access = .view }
                AccessTile(
                    title: AssistantWording.name(of: .edit),
                    detail:
                        "Also creates, changes, and deletes events in calendars you can edit, including shared ones.",
                    isChosen: model.access == .edit
                ) { model.access = .edit }
            }
            .fixedSize(horizontal: false, vertical: true)
            if let failure = model.failure { SettingsWarning(message: Text(failure)) }
        }

        private func message(for obstacle: AddAssistantModel.Obstacle) -> LocalizedStringKey {
            switch obstacle {
            case .temporaryPlace:
                "macOS is running Daze from a temporary place. Move Daze to the Applications folder, open it from there, and try again."
            case .noHelper:
                "This copy of Daze is missing the part that assistants connect to. Install Daze again."
            }
        }
    }

    private struct AccessTile: View {
        let title: LocalizedStringKey
        let detail: LocalizedStringKey
        let isChosen: Bool
        let choose: () -> Void

        var body: some View {
            ChoiceTile(isChosen: isChosen, choose: choose) {
                VStack(alignment: .leading, spacing: Theme.Space.xxs) {
                    Text(title).font(Theme.Typeface.strong)
                    Text(detail)
                        .foregroundStyle(.dazeMuted)
                        .multilineTextAlignment(.leading)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
        }
    }

    // MARK: - Steps

    private struct ConnectSteps: View {
        let kind: AddAssistantModel.Kind
        let setup: NewAssistantView

        var body: some View {
            VStack(alignment: .leading, spacing: Theme.Space.l) {
                switch kind {
                case .claudeDesktop:
                    Step(1, "In Claude, open Settings > Developer and click Edit Config.")
                    Step(
                        2,
                        "Open claude_desktop_config.json in a text editor. If it’s empty, paste this configuration:"
                    )
                    SecretText(text: setup.configFile, name: "Configuration")
                    ExistingServers(entry: setup.configEntry)
                    Step(3, "Save the file, quit Claude, and open it again.")
                case .claudeCode:
                    Step(1, "Run this command in Terminal:")
                    SecretText(text: setup.claudeCodeCommand, name: "Command")
                    Step(2, "Start a new Claude Code session.")
                case .other:
                    Step(1, "Add this configuration to the assistant’s MCP settings:")
                    SecretText(text: setup.configFile, name: "Configuration")
                    ExistingServers(entry: setup.configEntry)
                    Step(2, "Restart the assistant.")
                }
            }
            SettingsWarning(
                message: Text(
                    "This text contains a key to your calendars. Don’t share it. Daze can’t show it again, but you can remove the assistant and add it again."
                ))
        }
    }

    private struct Step: View {
        let number: Int
        let text: LocalizedStringKey

        init(_ number: Int, _ text: LocalizedStringKey) {
            self.number = number
            self.text = text
        }

        var body: some View {
            HStack(alignment: .firstTextBaseline, spacing: Theme.Space.m) {
                Text(number, format: .number)
                    .font(Theme.Typeface.strong)
                    .foregroundStyle(.dazeAccent)
                Text(text).fixedSize(horizontal: false, vertical: true)
            }
            .accessibilityElement(children: .combine)
        }
    }

    /// For a file that must not be replaced as a whole.
    private struct ExistingServers: View {
        let entry: String

        var body: some View {
            TextWithActions {
                FormNote(
                    "If the file already has other content, keep it. Add “mcpServers” from this configuration next to it, or if that’s there too, add only Daze’s entry inside."
                )
            } actions: {
                CopyButton(title: "Copy entry", text: entry, kind: .secondary)
            }
        }
    }

    private struct SecretText: View {
        let text: String
        let name: LocalizedStringKey

        var body: some View {
            VStack(alignment: .leading, spacing: Theme.Space.m) {
                ScrollView {
                    Text(text)
                        .font(Theme.Typeface.code)
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                .scrollBounceBehavior(.basedOnSize)
                .frame(maxHeight: 250)
                .fixedSize(horizontal: false, vertical: true)
                .privacySensitive()
                .accessibilityLabel(name)
                CopyButton(title: "Copy", text: text)
            }
            .padding(Theme.Space.l)
            .background(.dazeLane, in: .rect(cornerRadius: Theme.Radius.lane))
        }
    }

    private struct CopyButton: View {
        @State private var copies = 0
        @State private var isCopied = false

        let title: LocalizedStringKey
        let text: String
        var kind = ControlKind.primary

        var body: some View {
            Button(isCopied ? "Copied" : title) {
                NSPasteboard.general.copySecret(text)
                copies += 1
            }
            .buttonStyle(DazeButtonStyle(kind: kind, size: .small))
            .task(id: copies) {
                guard copies > 0 else { return }
                isCopied = true
                try? await Task.sleep(for: .seconds(2))
                if !Task.isCancelled { isCopied = false }
            }
        }
    }
#endif
