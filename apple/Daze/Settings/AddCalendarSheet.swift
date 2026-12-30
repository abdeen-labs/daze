import SwiftUI

/// Creates a calendar on this Mac or in iCloud, or subscribes to one with its link.
struct AddCalendarSheet: View {
    @Environment(\.dismiss) private var dismiss
    @State private var model: AddCalendarModel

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
                FormPicker("Add", selection: $model.kind, current: currentKind) {
                    Text("New Calendar").tag(AddCalendarModel.Kind.local)
                    if model.offersICloud {
                        Text("iCloud Calendar").tag(AddCalendarModel.Kind.iCloud)
                    }
                    Text("Calendar Link").tag(AddCalendarModel.Kind.link)
                }
                #if os(macOS)
                    .pickerStyle(.segmented)
                    .labelsHidden()
                #endif
            } footer: {
                Text(explanation)
                    .foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            AddCalendarFields(model: model, submit: submit)
        }
        .formStyle(.grouped)
        .disabled(model.isWorking)
    }

    private var currentKind: Text {
        switch model.kind {
        case .local: Text("New Calendar")
        case .iCloud: Text("iCloud Calendar")
        case .link: Text("Calendar Link")
        }
    }

    private func cancel() {
        model.cancel()
        onFinish(nil)
        dismiss()
    }

    #if os(macOS)
        private var content: some View {
            VStack(spacing: 0) {
                fields
                    .scrollDisabled(true)
                    .fixedSize(horizontal: false, vertical: true)
                HStack {
                    if model.isWorking, model.kind == .link {
                        ProgressView().controlSize(.small)
                        Text("Loading the calendar…").foregroundStyle(.secondary)
                    }
                    Spacer()
                    Button("Cancel", role: .cancel, action: cancel)
                        .formButtonStyle()
                        .keyboardShortcut(.cancelAction)
                    Button(model.kind == .link ? "Subscribe" : "Create", action: submit)
                        .mainButtonStyle()
                        .keyboardShortcut(.defaultAction)
                        .disabled(!model.canSubmit)
                }
                .padding(.horizontal, 20)
                .padding(.bottom, 20)
            }
            .frame(width: 480)
        }
    #else
        private var content: some View {
            NavigationStack {
                fields
                    .navigationTitle("Add Calendar")
                    .navigationBarTitleDisplayMode(.inline)
                    .keepsBarButtons()
                    .toolbar {
                        ToolbarItem(placement: .cancellationAction) {
                            Button("Cancel", role: .cancel, action: cancel)
                        }
                        ToolbarItem(placement: .confirmationAction) {
                            if model.isWorking {
                                ProgressView().accessibilityLabel("Loading the calendar")
                            } else {
                                Button(model.kind == .link ? "Subscribe" : "Create", action: submit)
                                    .disabled(!model.canSubmit)
                            }
                        }
                    }
            }
        }
    #endif

    private var explanation: LocalizedStringResource {
        switch model.kind {
        case .local: Self.localExplanation
        case .iCloud: "A new calendar in your iCloud account, on all of your devices."
        case .link: "Follows a calendar someone publishes. You can see its events but not change them."
        }
    }

    #if os(macOS)
        private static let localExplanation: LocalizedStringResource =
            "A calendar kept on this Mac, for events you add in Daze."
    #else
        private static let localExplanation: LocalizedStringResource =
            "A calendar kept on this iPhone, for events you add in Daze."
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
    private enum Field { case name, address }

    @FocusState private var focus: Field?
    @Bindable var model: AddCalendarModel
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
        .defaultFocus($focus, model.kind == .link ? .address : .name)
        .onChange(of: model.kind) { focus = model.kind == .link ? .address : .name }
    }

    @ViewBuilder private var problem: some View {
        if let failure = model.failure {
            SettingsWarning(message: Text(failure))
        }
    }
}
