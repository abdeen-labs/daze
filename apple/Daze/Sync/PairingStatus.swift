import SwiftUI

/// While the devices settle a pairing, on both sides of it.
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

/// The step after a code was scanned.
struct PairingFinishing: View {
    let model: PairingModel

    var body: some View {
        PairingProgress(
            text: model.isWaitingForServer
                ? "The sync server can’t be reached right now. Daze keeps trying."
                : "The code was scanned. Finishing…")
    }
}

struct PairingFailure: View {
    let failure: PairingModel.Failure

    var body: some View {
        VStack(alignment: .leading, spacing: Theme.Space.s) {
            if failure.isAlarm {
                Label(
                    "Someone Else May Have Used the Code",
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
