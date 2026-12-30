import DazeFFI
import SwiftUI

/// Compact status line for ongoing sync progress and transient errors.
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
        case .trouble(.offline): Text("Offline. Sync will resume when online.")
        case .trouble(.serverBusy): Text("Sync server busy. Retrying automatically.")
        case .trouble(.secretsUnavailable): Text("Waiting for Keychain access.")
        case .trouble(.failed): Text("Last sync failed. Retrying automatically.")
        case .upToDate(let date):
            Text("Synced \(date, format: .relative(presentation: .named))")
        case .notSyncedYet: Text("Not synced yet")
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
