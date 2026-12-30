import SwiftUI

/// Progress indicator shown during pairing.
struct PairingProgress: View {
    let text: LocalizedStringKey

    var body: some View {
        VStack(spacing: Theme.Space.l) {
            ProgressView().controlSize(.small)
            Text(text).foregroundStyle(.secondary).multilineTextAlignment(.center)
        }
        .frame(maxWidth: .infinity)
    }
}

/// Progress view shown after a pairing code is scanned.
struct PairingFinishing: View {
    let model: PairingModel

    var body: some View {
        PairingProgress(
            text: model.isWaitingForServer
                ? "Can’t reach the sync server. Retrying automatically."
                : "Code scanned. Finishing setup…")
    }
}

struct PairingFailure: View {
    let failure: PairingModel.Failure

    var body: some View {
        VStack(alignment: .leading, spacing: Theme.Space.s) {
            if failure.isAlarm {
                Label(
                    "Possible Unauthorized Access",
                    systemImage: "exclamationmark.triangle.fill"
                )
                .fontWeight(.semibold)
                .foregroundStyle(.dazeAccentInk)
            }
            Text(failure.message).fixedSize(horizontal: false, vertical: true)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}
