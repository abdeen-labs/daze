import DazeFFI
import SwiftUI

/// Displays a new recovery key and prompts the user to confirm two groups.
struct RecoveryKeyView: View {
    @Bindable var model: RecoveryKeyModel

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
                    "Save this recovery key somewhere safe. It’s only shown once and is required to recover your account if you lose all devices."
                )
                .foregroundStyle(.dazeMuted)
                .fixedSize(horizontal: false, vertical: true)
                RecoveryKeyGrid(groups: groups)
            }
        case .asking:
            VStack(alignment: .leading, spacing: Theme.Space.l) {
                Text("Enter these two groups to confirm:")
                    .fixedSize(horizontal: false, vertical: true)
                WrappingLine(spacing: Theme.Space.xl) {
                    if model.positions.count == 2 {
                        GroupField(position: model.positions[0], text: $model.first)
                        GroupField(position: model.positions[1], text: $model.second)
                    }
                }
                if let mismatch = model.mismatch {
                    Label(mismatch, icon: .alert)
                        .foregroundStyle(.dazeDanger)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Button("Show key again") { model.show() }
                    .buttonStyle(.dazeSecondary)
            }
        }
    }
}

/// Numbered recovery key groups. Non-selectable to avoid accidental clipboard exposure.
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

private struct GroupField: View {
    @ScaledMetric(relativeTo: .body) private var width: CGFloat = 120

    let position: Int
    @Binding var text: String

    var body: some View {
        VStack(alignment: .leading, spacing: Theme.Space.xs) {
            Text("Group \(position)").font(Theme.Typeface.note).foregroundStyle(.dazeMuted)
            TextField("", text: $text)
                .font(Theme.Typeface.code)
                .codeEntry()
                .fieldSurface("Group \(position)")
                .frame(width: width)
        }
    }
}
