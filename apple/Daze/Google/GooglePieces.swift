import DazeFFI
import SwiftUI

/// Selectable option card with a radio indicator and tinted selected background.
struct ChoiceTile<Content: View>: View {
    @Environment(\.colorSchemeContrast) private var contrast

    let isChosen: Bool
    let choose: () -> Void
    @ViewBuilder let content: Content

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: Theme.Radius.lane)
        Button(action: choose) {
            HStack(alignment: .firstTextBaseline, spacing: 10) {
                RadioMark(isChosen: isChosen)
                content.frame(maxWidth: .infinity, alignment: .leading)
            }
            .padding(Theme.Space.l)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .background(isChosen ? .dazeToday : .dazeLane, in: shape)
            .overlay {
                if contrast == .increased {
                    shape.strokeBorder(isChosen ? .dazeAccent : .dazeMuted, lineWidth: 1.5)
                }
            }
            .contentShape(shape)
        }
        .buttonStyle(.plain)
        .focusRing(shape)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(isChosen ? .isSelected : [])
    }
}

private struct RadioMark: View {
    let isChosen: Bool

    var body: some View {
        ZStack {
            if isChosen {
                Circle().fill(.dazeAccent)
                Icon(.check, size: 11).foregroundStyle(.dazeOnAccent)
            } else {
                Circle().strokeBorder(.dazeMuted, lineWidth: Theme.Switch.line)
            }
        }
        .frame(width: 18, height: 18)
        .alignmentGuide(.firstTextBaseline) { $0.height * 0.78 }
        .accessibilityHidden(true)
    }
}

/// Numeric badge pill.
struct CountPill: View {
    let count: Int

    var body: some View {
        Text(count, format: .number)
            .font(Theme.Typeface.hour.weight(.bold))
            .foregroundStyle(.dazeOnAccent)
            .padding(.horizontal, 7)
            .frame(minWidth: 20, minHeight: 20)
            .background(.dazeAccent, in: Pill())
    }
}

#if os(macOS)
    /// Standard Cancel and confirm action row for macOS sheets.
    struct SheetActions: View {
        let confirm: LocalizedStringKey
        var role: ButtonRole?
        var isWorking = false
        var canConfirm = true
        let cancel: () -> Void
        let action: () -> Void

        var body: some View {
            HStack(spacing: Theme.Space.s) {
                Spacer()
                if isWorking { ProgressView().controlSize(.small) }
                Button("Cancel", role: .cancel, action: cancel)
                    .buttonStyle(.dazeQuiet)
                    .keyboardShortcut(.cancelAction)
                Button(confirm, role: role, action: action)
                    .keyboardShortcut(.defaultAction)
                    .buttonStyle(.dazePrimary)
                    .disabled(!canConfirm || isWorking)
            }
        }
    }
#endif
