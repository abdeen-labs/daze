import DazeFFI
import SwiftUI

/// Shows a new recovery key and asks for two of its groups. The surrounding sheet has the
/// buttons.
struct RecoveryKeyView: View {
    @Bindable var model: RecoveryKeyModel

    var body: some View {
        switch model.phase {
        case .loading:
            ProgressView().controlSize(.small).frame(maxWidth: .infinity, minHeight: 120)
        case .failed(let message):
            Text(message)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
        case .showing(let groups):
            VStack(alignment: .leading, spacing: Theme.Space.l) {
                Text(
                    "This is your recovery key. Write it down on paper and keep it somewhere safe, apart from your devices."
                )
                .fixedSize(horizontal: false, vertical: true)
                RecoveryKeyGrid(groups: groups)
                VStack(alignment: .leading, spacing: Theme.Space.s) {
                    Text(
                        "Daze can’t show it again. If you lose every device, it’s the only way back into your account."
                    )
                    .fontWeight(.medium)
                    Text(
                        "Anyone who has it can get into your account, so don’t keep it in a photo or a message."
                    )
                    .foregroundStyle(.secondary)
                }
                .fixedSize(horizontal: false, vertical: true)
            }
        case .asking:
            VStack(alignment: .leading, spacing: Theme.Space.l) {
                Text("To make sure it’s written down right, type these two groups from your paper.")
                    .fixedSize(horizontal: false, vertical: true)
                ControlRow(spacing: Theme.Space.xl) {
                    if model.positions.count == 2 {
                        GroupField(position: model.positions[0], text: $model.first)
                        GroupField(position: model.positions[1], text: $model.second)
                    }
                }
                if let mismatch = model.mismatch {
                    Label(mismatch, systemImage: "exclamationmark.circle")
                        .foregroundStyle(.dazeAccentInk)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Button("Show the Key Again") { model.show() }
                    .formButtonStyle()
            }
        }
    }
}

/// The key's groups with their numbers. They can't be selected, so that the key doesn't end up
/// on the clipboard, which other devices and apps can read.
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
            // A group's place is what it is: the same letters can come twice.
            ForEach(Array(groups.enumerated()), id: \.offset) { index, group in
                HStack(alignment: .firstTextBaseline, spacing: Theme.Space.s) {
                    Text(index + 1, format: .number)
                        .font(.caption.monospacedDigit())
                        .foregroundStyle(.secondary)
                    Text(group)
                        .font(.title2.monospaced().weight(.semibold))
                        .speechSpellsOutCharacters()
                }
                .accessibilityElement(children: .combine)
            }
        }
        .padding(Theme.Space.xl)
        .background(.dayWash(.selected), in: .rect(cornerRadius: Theme.Radius.control))
        .privacySensitive()
    }
}

private struct GroupField: View {
    @ScaledMetric(relativeTo: .body) private var width: CGFloat = 120

    let position: Int
    @Binding var text: String

    var body: some View {
        VStack(alignment: .leading, spacing: Theme.Space.xs) {
            Text("Group \(position)").font(.caption).foregroundStyle(.secondary)
            TextField("", text: $text)
                .font(.body.monospaced())
                .codeEntry()
                .sheetField("Group \(position)")
                .frame(width: width)
        }
    }
}
