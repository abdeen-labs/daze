import DazeFFI
import SwiftUI

/// Shows a new recovery key with a button to copy it.
struct RecoveryKeyView: View {
    let model: RecoveryKeyModel

    var body: some View {
        switch model.phase {
        case .loading:
            ProgressView().controlSize(.small).frame(maxWidth: .infinity, minHeight: 120)
        case .failed(let message):
            Text(message)
                .foregroundStyle(.dazeMuted)
                .fixedSize(horizontal: false, vertical: true)
        case .showing(let groups):
            VStack(alignment: .leading, spacing: Theme.Space.l) {
                Text(
                    "Save this key somewhere safe, such as your password manager. If you lose all your devices, it’s the only way back into your account. Daze can’t show it again."
                )
                .foregroundStyle(.dazeMuted)
                .fixedSize(horizontal: false, vertical: true)
                RecoveryKeyGrid(groups: groups)
                CopySecretButton("Copy key", text: groups.joined(separator: "-"), kind: .secondary)
            }
        }
    }
}

/// Numbered recovery key groups. Not selectable, because the copy button keeps the key off the
/// user's other devices and out of clipboard managers.
private struct RecoveryKeyGrid: View {
    @ScaledMetric(relativeTo: .title2) private var groupWidth: CGFloat = 96

    let groups: [String]

    private var columns: [GridItem] {
        #if os(macOS)
            Array(repeating: GridItem(.flexible()), count: 3)
        #else
            [GridItem(.adaptive(minimum: groupWidth))]
        #endif
    }

    var body: some View {
        LazyVGrid(columns: columns, spacing: Theme.Space.l) {
            // Key by index since the same group can appear more than once.
            ForEach(Array(groups.enumerated()), id: \.offset) { index, group in
                HStack(alignment: .firstTextBaseline, spacing: Theme.Space.s) {
                    Text(index + 1, format: .number)
                        .font(Theme.Typeface.hour)
                        .foregroundStyle(.dazeMuted)
                    Text(group)
                        .font(Theme.Typeface.largeCode)
                        .speechSpellsOutCharacters()
                }
                .accessibilityElement(children: .combine)
            }
        }
        .padding(Theme.Space.xl)
        .background(.dazeLane, in: .rect(cornerRadius: Theme.Radius.card))
        .privacySensitive()
    }
}
