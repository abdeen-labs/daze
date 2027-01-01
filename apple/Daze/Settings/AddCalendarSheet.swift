import SwiftUI

/// Creates a local or iCloud calendar, or subscribes to a calendar URL.
struct AddCalendarSheet: View {
    @Environment(\.dismiss) private var dismiss
    @State private var model: AddCalendarModel
    @FocusState private var focus: AddCalendarFields.Field?

    /// Gets the new calendar's ID, or nil when nothing was added.
    let onFinish: (String?) -> Void

    init(model: AddCalendarModel, onFinish: @escaping (String?) -> Void) {
        self.model = model
        self.onFinish = onFinish
    }

    var body: some View {
        content
            .interactiveDismissDisabled(model.isWorking)
    }

    private var fields: some View {
        Form {
            Section {
                SegmentedChoice(label: "Kind", selection: $model.kind, choices: kinds, fillsWidth: true) {
                    switch $0 {
                    case .local: Text("New")
                    case .iCloud: Text(verbatim: "iCloud")
                    case .link: Text("Link")
                    }
                }
            } footer: {
                Text(explanation)
            }
            AddCalendarFields(model: model, focus: $focus, submit: submit)
        }
        .formStyle(.daze)
        .defaultFocus($focus, model.firstField)
        .onChange(of: model.kind) { focus = model.firstField }
        .disabled(model.isWorking)
    }

    private var kinds: [AddCalendarModel.Kind] {
        model.offersICloud ? [.local, .iCloud, .link] : [.local, .link]
    }

    private func cancel() {
        model.cancel()
        onFinish(nil)
        dismiss()
    }

    #if os(macOS)
        private var content: some View {
            VStack(alignment: .leading, spacing: 0) {
                Text("Add calendar")
                    .font(Theme.Typeface.page)
                    .accessibilityAddTraits(.isHeader)
                    .padding(.horizontal, DazeFormStyle.margin)
                    .padding(.top, Theme.Space.xxl)
                    .padding(.bottom, Theme.Space.xs)
                fields
                    .scrollDisabled(true)
                    .fixedSize(horizontal: false, vertical: true)
                SheetActions(
                    confirm: confirm, isWorking: model.isWorking, canConfirm: model.canSubmit,
                    cancel: cancel, action: submit
                )
                .padding(.horizontal, DazeFormStyle.margin)
                .padding(.bottom, Theme.Space.xxl)
            }
            .frame(width: 480)
            .dazeSheet()
        }
    #else
        private var content: some View {
            PhoneSheet(
                "Add calendar", confirm: confirm, isWorking: model.isWorking,
                canConfirm: model.canSubmit, cancel: cancel, action: submit
            ) { fields }
        }
    #endif

    private var confirm: LocalizedStringKey { model.kind == .link ? "Subscribe" : "Create" }

    private var explanation: LocalizedStringResource {
        switch model.kind {
        case .local: Self.localExplanation
        case .iCloud: "Synced via iCloud."
        case .link: "Read-only subscription to a calendar URL."
        }
    }

    #if os(macOS)
        private static let localExplanation: LocalizedStringResource = "Stored on this Mac."
    #else
        private static let localExplanation: LocalizedStringResource = "Stored on this iPhone."
    #endif

    private func submit() {
        Task {
            guard let id = await model.submit() else { return }
            onFinish(id)
            dismiss()
        }
    }
}

private struct AddCalendarFields: View {
    enum Field { case name, address }

    @Bindable var model: AddCalendarModel
    @FocusState.Binding var focus: Field?
    let submit: () -> Void

    var body: some View {
        Section {
            if model.kind == .link {
                LabeledTextField(
                    "Address", text: $model.address, prompt: Text(verbatim: "https:// or webcal://"))
                    .autocorrectionDisabled()
                    .webAddressEntry()
                    .focused($focus, equals: .address)
                    .onSubmit(submit)
                problem
            }
            LabeledTextField(
                "Name", text: $model.name,
                prompt: model.kind == .link ? Text("From the calendar") : Text("Work, Home, Travel…"))
                .focused($focus, equals: .name)
                .onSubmit(submit)
            if model.kind != .link { problem }
            ColorField(hex: model.color) { model.color = $0 }
        }
    }

    @ViewBuilder private var problem: some View {
        if let failure = model.failure {
            SettingsWarning(message: Text(failure))
        }
    }
}

extension AddCalendarModel {
    fileprivate var firstField: AddCalendarFields.Field { kind == .link ? .address : .name }
}
