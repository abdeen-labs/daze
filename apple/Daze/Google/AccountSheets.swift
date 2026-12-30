import DazeFFI
import SwiftUI

/// Asks how far signing out should go. Both ways lose what Google doesn't have yet.
struct SignOutSheet: View {
    @Environment(\.dismiss) private var dismiss
    @State private var everywhere = false
    @State private var isWorking = false

    let account: AccountView
    let commands: SettingsCommands

    var body: some View {
        #if os(macOS)
            VStack(alignment: .leading, spacing: Theme.Space.xl) {
                content
                SheetActions(
                    confirm: "Sign Out", isWorking: isWorking, cancel: { dismiss() },
                    action: signOut)
            }
            .padding(Theme.Space.xxl)
            .frame(width: 460)
            .interactiveDismissDisabled(isWorking)
        #else
            PhoneSheet(
                "Sign Out", confirm: "Sign Out", isWorking: isWorking, cancel: { dismiss() },
                action: signOut
            ) {
                ScrollView {
                    VStack(alignment: .leading, spacing: Theme.Space.xl) { content }
                        .padding(Theme.Space.xl)
                }
            }
        #endif
    }

    #if os(macOS)
        private static let here: LocalizedStringKey = "On this Mac"
    #else
        private static let here: LocalizedStringKey = "On this iPhone"
    #endif

    @ViewBuilder private var content: some View {
        Text("Sign Out of \(account.displayName)")
            .font(Theme.Typeface.detailTitle)
            .fixedSize(horizontal: false, vertical: true)
            .accessibilityAddTraits(.isHeader)
        VStack(spacing: Theme.Space.m) {
            ChoiceTile(isChosen: !everywhere) {
                everywhere = false
            } content: {
                Choice(
                    title: Self.here,
                    detail: "Takes its calendars out of Daze here. Nothing changes on Google or on your other devices.")
            }
            // Google can only be asked to with a login that still works.
            if !account.needsSignIn {
                ChoiceTile(isChosen: everywhere) {
                    everywhere = true
                } content: {
                    Choice(
                        title: "Everywhere",
                        detail: "Also ends Daze’s access to this Google account, which signs it out on all your devices. Your calendars stay on Google.")
                }
            }
        }
        .fixedSize(horizontal: false, vertical: true)
        if account.unsentChanges > 0 {
            SettingsWarning(
                message: Text(
                    "Changes that haven’t reached Google yet will be lost: \(Int(account.unsentChanges))"))
        }
    }

    private func signOut() {
        let (id, everywhere) = (account.id, everywhere)
        isWorking = true
        Task {
            await commands.performAsync(.signOut) {
                try await $0.signOut(accountId: id, everywhere: everywhere)
            }
            // A failure shows on the settings window, which a sheet would cover.
            dismiss()
        }
    }
}

private struct Choice: View {
    let title: LocalizedStringKey
    let detail: LocalizedStringKey

    var body: some View {
        VStack(alignment: .leading, spacing: Theme.Space.xxs) {
            Text(title).fontWeight(.medium)
            Text(detail)
                .foregroundStyle(.secondary)
                .multilineTextAlignment(.leading)
                .fixedSize(horizontal: false, vertical: true)
        }
    }
}

/// Creates a calendar on Google.
struct NewGoogleCalendarSheet: View {
    @Environment(\.dismiss) private var dismiss
    @FocusState private var isNaming: Bool
    @State private var name = ""
    @State private var color: String
    @State private var isWorking = false
    @State private var failure: String?

    let accountID: String
    let commands: SettingsCommands

    init(accountID: String, usedColors: [String], commands: SettingsCommands) {
        color = CalendarColor.unused(among: usedColors).hex
        self.accountID = accountID
        self.commands = commands
    }

    var body: some View {
        #if os(macOS)
            sheet
        #else
            PhoneSheet(
                "New Google Calendar", confirm: "Create", isWorking: isWorking,
                canConfirm: !trimmedName.isEmpty, cancel: { dismiss() }, action: create
            ) {
                Form {
                    LabeledTextField("Name", text: $name, prompt: Text("Work, Home, Travel…"))
                        .focused($isNaming)
                    ColorField(hex: color) { color = $0 }
                    if let failure { SettingsWarning(message: Text(failure)) }
                }
                .onAppear { isNaming = true }
            }
        #endif
    }

    #if os(macOS)
        private var sheet: some View {
            VStack(alignment: .leading, spacing: Theme.Space.xl) {
                Text("New Google Calendar")
                    .font(Theme.Typeface.detailTitle)
                    .accessibilityAddTraits(.isHeader)
                Grid(alignment: .leadingFirstTextBaseline, verticalSpacing: Theme.Space.l) {
                    GridRow {
                        Text("Name")
                        TextField("Name", text: $name, prompt: Text("Work, Home, Travel…"))
                            .labelsHidden()
                            .focused($isNaming)
                    }
                    GridRow {
                        Text("Color")
                        CalendarColorPicker(hex: color) { color = $0 }
                    }
                }
                if let failure { SettingsWarning(message: Text(failure)) }
                SheetActions(
                    confirm: "Create", isWorking: isWorking, canConfirm: !trimmedName.isEmpty,
                    cancel: { dismiss() }, action: create)
            }
            .disabled(isWorking)
            .padding(Theme.Space.xxl)
            .frame(width: 460)
            .defaultFocus($isNaming, true)
            .interactiveDismissDisabled(isWorking)
        }
    #endif

    private var trimmedName: String { name.trimmingCharacters(in: .whitespacesAndNewlines) }

    private func create() {
        let (id, name, color) = (accountID, trimmedName, color)
        isWorking = true
        failure = nil
        Task {
            do {
                _ = try await commands.engine.runAsync {
                    try await $0.createGoogleCalendar(accountId: id, name: name, color: color)
                }
                dismiss()
            } catch {
                failure = UserNotice(error, during: .addGoogleCalendar).message
            }
            isWorking = false
        }
    }
}
