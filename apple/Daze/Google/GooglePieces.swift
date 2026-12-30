import DazeFFI
import SwiftUI

/// One of several ways to go, as a panel to click: an outline, and a filled mark once it is
/// chosen.
struct ChoiceTile<Content: View>: View {
    let isChosen: Bool
    let choose: () -> Void
    @ViewBuilder let content: Content

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: Theme.Radius.block)
        Button(action: choose) {
            HStack(alignment: .firstTextBaseline, spacing: Theme.Space.m) {
                Image(systemName: isChosen ? "checkmark.circle.fill" : "circle")
                    .foregroundStyle(isChosen ? Color.dazeAccentInk : .secondary)
                    .accessibilityHidden(true)
                content
                Spacer(minLength: 0)
            }
            .padding(Theme.Space.l)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .background(isChosen ? AnyShapeStyle(.dayWash(.selected)) : AnyShapeStyle(.clear))
            .clipShape(shape)
            .overlay {
                shape.strokeBorder(
                    isChosen ? AnyShapeStyle(.dazeAccentInk) : AnyShapeStyle(.gridEdge),
                    lineWidth: isChosen ? Theme.Event.hollowDotLine : Theme.Space.hairline)
            }
            .contentShape(shape)
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(isChosen ? .isSelected : [])
    }
}

/// How many things wait, in a small pill.
struct CountPill: View {
    let count: Int

    var body: some View {
        Text(count, format: .number)
            .font(.caption.weight(.semibold).monospacedDigit())
            .foregroundStyle(.white)
            .padding(.horizontal, Theme.Space.s)
            .padding(.vertical, 1)
            .background(.dazeAccent, in: .capsule)
    }
}

/// A calendar's color as the swatch next to its name.
struct CalendarMark: View {
    @Environment(\.colorScheme) private var scheme
    @Environment(\.colorSchemeContrast) private var contrast

    let hex: String

    var body: some View {
        CalendarSwatchMark(color: EventPalette(hex: hex, scheme, contrast).mark.color)
    }
}

#if os(macOS)
    /// The buttons along the bottom of a sheet.
    struct SheetActions: View {
        let confirm: LocalizedStringKey
        var role: ButtonRole?
        var isWorking = false
        var canConfirm = true
        let cancel: () -> Void
        let action: () -> Void

        var body: some View {
            HStack {
                Spacer()
                if isWorking { ProgressView().controlSize(.small) }
                Button("Cancel", role: .cancel, action: cancel)
                    .formButtonStyle()
                    .keyboardShortcut(.cancelAction)
                Button(confirm, role: role, action: action)
                    .keyboardShortcut(.defaultAction)
                    .mainButtonStyle()
                    .disabled(!canConfirm || isWorking)
            }
        }
    }
#endif
