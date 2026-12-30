import DazeFFI
import SwiftUI

/// How syncing goes, in a quiet line. Nothing here needs the person.
nonisolated enum SyncProgress: Equatable, Sendable {
    case syncing
    case trouble(SyncTrouble)
    case upToDate(Date)
    case notSyncedYet

    init(_ state: SyncState) {
        if state.isSyncing {
            self = .syncing
        } else if let trouble = state.trouble {
            self = .trouble(trouble)
        } else if let last = state.lastSyncedMs {
            self = .upToDate(Date(ms: last))
        } else {
            self = .notSyncedYet
        }
    }

    var wording: Text {
        switch self {
        case .syncing: Text("Syncing…")
        case .trouble(.offline): Text("Offline. Daze syncs once the server can be reached.")
        case .trouble(.serverBusy): Text("The sync server is busy. Daze tries again by itself.")
        case .trouble(.secretsUnavailable):
            Text("Waiting for the Keychain to be unlocked.")
        case .trouble(.failed): Text("The last sync didn’t work. Daze tries again by itself.")
        case .upToDate(let date):
            Text("Up to date as of \(date, format: .relative(presentation: .named))")
        case .notSyncedYet: Text("Not synced yet since Daze was opened")
        }
    }

    var symbol: String {
        switch self {
        case .trouble(.offline): "wifi.slash"
        case .trouble: "clock.arrow.circlepath"
        case .upToDate: "checkmark.circle"
        case .syncing, .notSyncedYet: "arrow.triangle.2.circlepath"
        }
    }
}

struct SyncStatusLine: View {
    let progress: SyncProgress

    var body: some View {
        HStack(spacing: Theme.Space.s) {
            if progress == .syncing {
                ProgressView().controlSize(.mini).accessibilityHidden(true)
            } else {
                Image(systemName: progress.symbol).accessibilityHidden(true)
            }
            progress.wording.fixedSize(horizontal: false, vertical: true)
        }
        .foregroundStyle(.secondary)
    }
}
