import DazeFFI
import SwiftUI

enum RecoveryKeyWording {
    /// Who replaced the recovery key, and when.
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

/// Asks about every change of the recovery key since the person last confirmed their devices,
/// before the devices are confirmed.
struct KeyChangeSheet: View {
    @Environment(\.dismiss) private var dismiss
    @State private var isWorking = false
    @State private var failure: String?

    let question: RecoveryKeyQuestion
    let sync: SyncModel
    let show: (SyncSheet?) -> Void

    var body: some View {
        let changes = question.changes
        SyncSheetFrame(title: "Was That You?") {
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
                    ? "If that wasn’t you, someone else has had a key to your account."
                    : "If one of these wasn’t you, someone else has had a key to your account."
            )
            .fixedSize(horizontal: false, vertical: true)
            if let failure { SettingsWarning(message: Text(failure)) }
            SyncSheetButtons(
                confirm: changes.count == 1 ? "Yes, I Replaced It" : "Yes, All of Them Were Me",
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
    /// Whom to remove for a change that wasn't the person's: the device that made it, if it is
    /// still there and isn't this one, which can't remove itself. A removal of nobody replaces
    /// the keys, and both come with a new recovery key.
    func devicesToRemove(ifNotMine change: RecoveryKeyChange) -> [String] {
        guard let by = change.by, by.id != thisDeviceID,
            devices?.devices.contains(where: { $0.id == by.id }) == true
        else { return [] }
        return [by.id]
    }
}
