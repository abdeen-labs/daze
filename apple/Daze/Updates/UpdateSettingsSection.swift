#if os(macOS)
    import SwiftUI

    /// Settings section mirroring `UpdateModel` state and triggering update actions.
    struct UpdateSettingsSection: View {
        @Environment(AppModel.self) private var model

        var body: some View {
            @Bindable var updates = model.updates
            Section("Updates") {
                Toggle(isOn: $updates.checksAutomatically) {
                    LabelWithNote("Check for updates automatically", note: "Once a day.")
                }
                LabeledContent {
                    let action = updates.action
                    Button(action?.title ?? String(localized: "Check now")) {
                        (action?.run ?? updates.check)()
                    }
                    .buttonStyle(.dazeSmall)
                    .disabled(!updates.canAct)
                } label: {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Daze \(Bundle.main.version)")
                        if updates.stage != .idle { FormNote(Text(updates.title)) }
                    }
                }
            }
            .motion(Theme.Motion.slide, value: updates.title)
        }
    }

    nonisolated extension Bundle {
        /// Marketing version string from `CFBundleShortVersionString` (for example, "1.2").
        fileprivate var version: String {
            object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? ""
        }
    }
#endif
