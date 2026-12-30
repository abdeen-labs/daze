#if os(iOS)
    import SwiftUI

    extension View {
        /// Keeps Cancel and the confirming button in reach while the page is scrolled. Where
        /// the screen is short the system would hide the bar.
        func keepsBarButtons() -> some View {
            toolbarMinimizationBehavior(.never, for: .navigationBar)
        }
    }

    /// A sheet that asks for something: Cancel, a title, and the button that does it.
    struct PhoneSheet<Content: View>: View {
        private let title: LocalizedStringKey
        private let confirm: LocalizedStringKey
        private let isWorking: Bool
        private let canConfirm: Bool
        private let cancel: () -> Void
        private let action: () -> Void
        private let content: Content

        init(
            _ title: LocalizedStringKey, confirm: LocalizedStringKey, isWorking: Bool,
            canConfirm: Bool = true, cancel: @escaping () -> Void, action: @escaping () -> Void,
            @ViewBuilder content: () -> Content
        ) {
            self.title = title
            self.confirm = confirm
            self.isWorking = isWorking
            self.canConfirm = canConfirm
            self.cancel = cancel
            self.action = action
            self.content = content()
        }

        var body: some View {
            NavigationStack {
                content
                    .disabled(isWorking)
                    .navigationTitle(title)
                    .navigationBarTitleDisplayMode(.inline)
                    .keepsBarButtons()
                    .toolbar {
                        ToolbarItem(placement: .cancellationAction) {
                            Button("Cancel", role: .cancel, action: cancel).disabled(isWorking)
                        }
                        ToolbarItem(placement: .confirmationAction) {
                            if isWorking {
                                ProgressView()
                            } else {
                                Button(confirm, action: action).disabled(!canConfirm)
                            }
                        }
                    }
            }
            .interactiveDismissDisabled(isWorking)
        }
    }
#endif
