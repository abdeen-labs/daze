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

    var icon: DazeIcon {
        switch self {
        case .trouble(.offline): .offline
        case .trouble: .clock
        case .upToDate: .done
        case .syncing, .notSyncedYet: .sync
        }
    }
}

struct SyncStatusLine: View {
    /// Shared with the notices below the line, so that all their text starts at one edge.
    static let iconColumn: CGFloat = 20

    let progress: SyncProgress

    var body: some View {
        HStack(spacing: Theme.Space.m) {
            Group {
                if progress == .syncing {
                    ProgressView().controlSize(.mini).accessibilityHidden(true)
                } else {
                    Icon(progress.icon, size: 16)
                }
            }
            .frame(minWidth: Self.iconColumn)
            progress.wording.fixedSize(horizontal: false, vertical: true)
        }
        .foregroundStyle(.dazeMuted)
    }
}
