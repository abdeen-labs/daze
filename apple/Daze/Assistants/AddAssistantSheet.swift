#if os(macOS)
    import DazeFFI
    import SwiftUI

    /// Sheet for registering an MCP assistant and displaying its generated client configuration.
    /// Daze does not modify external app config files directly.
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
            // Prevent accidental dismissal while submitting or while the one-time token is shown.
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
            LabeledTextField("Name", text: $model.name, prompt: Text("Assistant name"))
                .onSubmit(submit)
            VStack(spacing: Theme.Space.m) {
                AccessTile(
                    title: AssistantWording.name(of: .view),
                    detail: "Reads events and finds free time.", isChosen: model.access == .view
                ) { model.access = .view }
                AccessTile(
                    title: AssistantWording.name(of: .edit),
                    detail:
                        "Also creates, edits, and deletes events in writable calendars, including shared ones.",
                    isChosen: model.access == .edit
                ) { model.access = .edit }
            }
            .fixedSize(horizontal: false, vertical: true)
            if let failure = model.failure { SettingsWarning(message: Text(failure)) }
        }

        private func message(for obstacle: AddAssistantModel.Obstacle) -> LocalizedStringKey {
            switch obstacle {
            case .temporaryPlace:
                "Daze is running from a temporary location. Move Daze to Applications, reopen it, and try again."
            case .noHelper:
                "This build is missing the assistant helper. Reinstall Daze."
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
                    Step(3, "Save the file and restart Claude.")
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
                    "Contains your access token. Keep it private — it’s only shown once."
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

    /// Copy control for merging only the `daze` entry into an existing MCP config file.
    private struct ExistingServers: View {
        let entry: String

        var body: some View {
            TextWithActions {
                FormNote(
                    "If the file already has content, merge the “daze” entry into its “mcpServers” object."
                )
            } actions: {
                CopySecretButton("Copy entry", text: entry, kind: .secondary)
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
                .fadesScrollEdges()
                .frame(maxHeight: 250)
                .fixedSize(horizontal: false, vertical: true)
                .privacySensitive()
                .accessibilityLabel(name)
                CopySecretButton("Copy", text: text)
            }
            .padding(Theme.Space.l)
            .background(.dazeLane, in: .rect(cornerRadius: Theme.Radius.lane))
        }
    }
#endif
