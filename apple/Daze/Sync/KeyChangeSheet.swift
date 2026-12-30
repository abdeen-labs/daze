import DazeFFI
import SwiftUI

enum RecoveryKeyWording {
    /// Formats who replaced the recovery key and when.
    static func change(_ by: ListedDeviceView?, _ atMs: Int64, on thisDeviceID: String?) -> Text {
        let date = Date(ms: atMs)
        let format = Date.FormatStyle.dateTime.year().month().day().hour().minute()
        guard let by else {
            return Text("The recovery key was replaced on \(date, format: format).")
        }
        return by.id == thisDeviceID
            ? Text(
                "The recovery key was replaced on \(DeviceWording.thisDevice) on \(date, format: format)."
            )
            : Text(
                "“\(DeviceWording.name(by.name))” replaced the recovery key on \(date, format: format)."
            )
    }
}

/// Confirms any recovery key changes that occurred since the user last confirmed their devices.
struct KeyChangeSheet: View {
    @Environment(\.dismiss) private var dismiss
    @State private var isWorking = false
    @State private var failure: String?

    let question: RecoveryKeyQuestion
    let sync: SyncModel
    let show: (SyncSheet?) -> Void

    var body: some View {
        let changes = question.changes
        SyncSheetFrame(title: "Recovery Key Replaced") {
            ForEach(Array(changes.enumerated()), id: \.offset) { _, change in
                TextWithActions {
                    RecoveryKeyWording.change(change.by, change.atMs, on: sync.thisDeviceID)
                        .fixedSize(horizontal: false, vertical: true)
                } actions: {
                    Button("Not Me…") {
                        show(.remove(sync.devicesToRemove(ifNotMine: change)))
                    }
                    .formButtonStyle(small: true)
                }
            }
            Text(
                changes.count == 1
                    ? "If you didn’t make this change, someone else may have access to your account."
                    : "If you didn’t make one of these changes, someone else may have access to your account."
            )
            .fixedSize(horizontal: false, vertical: true)
            if let failure { SettingsWarning(message: Text(failure)) }
            SyncSheetButtons(
                confirm: changes.count == 1 ? "Confirm Change" : "Confirm All Changes",
                isWorking: isWorking, cancel: { dismiss() }, action: accept)
        }
        .disabled(isWorking)
        .interactiveDismissDisabled(isWorking)
    }

    private func accept() {
        isWorking = true
        failure = nil
        Task {
            do {
                try await sync.acceptKeyChanges(question)
                dismiss()
            } catch {
                failure = UserNotice(error, during: .confirmDevices).message
            }
            isWorking = false
        }
    }
}

extension SyncModel {
    /// Returns the device that made an unauthorized key change if it is still in the account and
    /// isn't this device. An empty array triggers a key rotation and new recovery key without
    /// removing a device.
    func devicesToRemove(ifNotMine change: RecoveryKeyChange) -> [String] {
        guard let by = change.by, by.id != thisDeviceID,
            devices?.devices.contains(where: { $0.id == by.id }) == true
        else { return [] }
        return [by.id]
    }
}
