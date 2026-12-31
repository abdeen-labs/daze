import SwiftUI

/// Interaction state of a control.
nonisolated struct ControlState: Equatable {
    var isHovered = false
    var isPressed = false
    var isSelected = false
}

nonisolated enum ControlKind {
    /// Primary call to action for a window, card, or page.
    case primary
    case secondary
    /// Borderless button with background fill only on hover or press.
    case quiet
    /// Destructive action styling.
    case danger
}

nonisolated enum ControlExtent {
    case small, regular

    var height: CGFloat { self == .small ? Theme.Control.smallHeight : Theme.Control.height }
    var padding: CGFloat { self == .small ? 12 : 16 }
}

/// Standard pill button style for primary, secondary, quiet, and destructive actions.
struct DazeButtonStyle: ButtonStyle {
    let kind: ControlKind
    var size = ControlExtent.regular
    /// Circular icon-only button.
    var isIcon = false
    /// Appends a trailing chevron for menu and picker triggers.
    var opensChoices = false
    /// Expands horizontally to fill available width.
    var fillsWidth = false

    func makeBody(configuration: Configuration) -> some View {
        Face(configuration: configuration, style: self)
    }

    private struct Face: View {
        @Environment(\.isEnabled) private var isEnabled
        @Environment(\.colorSchemeContrast) private var contrast
        @State private var isHovered = false

        let configuration: Configuration
        let style: DazeButtonStyle

        var body: some View {
            let state = ControlState(
                isHovered: isHovered && isEnabled, isPressed: configuration.isPressed)
            let height = style.size.height
            label
                .font(Theme.Typeface.strong)
                .foregroundStyle(ink)
                .padding(.horizontal, style.isIcon ? 0 : padding)
                .padding(.vertical, 5)
                .frame(minWidth: height, minHeight: height)
                .frame(maxWidth: style.fillsWidth ? .infinity : nil)
                .background { ControlBackground(kind: kind, state: state) }
                .overlay {
                    if contrast == .increased, kind != .quiet {
                        Pill().strokeBorder(.dazeInk.opacity(0.7), lineWidth: 1.5)
                    }
                }
                .opacity(isEnabled ? 1 : 0.42)
                .focusRing(Pill())
                .contentShape(Pill())
                .onHover { isHovered = $0 }
                .animation(Theme.Motion.hover, value: state)
                .pressEffect(configuration.isPressed)
        }

        @ViewBuilder private var label: some View {
            if style.isIcon {
                configuration.label.labelStyle(.dazeIconOnly)
            } else {
                HStack(spacing: Theme.Space.s) {
                    configuration.label.labelStyle(PillLabelStyle())
                    if style.opensChoices { Icon(.down, size: 12).foregroundStyle(.dazeMuted) }
                }
                .onMacOneLine()
            }
        }

        private var kind: ControlKind {
            configuration.role == .destructive && style.kind != .primary && !style.isIcon
                ? .danger : style.kind
        }

        private var padding: CGFloat {
            kind == .quiet ? style.size.padding - 5 : style.size.padding
        }

        private var ink: DazeColor {
            switch kind {
            case .primary: .dazeOnAccent
            case .secondary: .dazeInk
            case .quiet: style.isIcon ? .dazeInk : .dazeAccent
            case .danger: .dazeDanger
            }
        }
    }
}

private struct ControlBackground: View {
    let kind: ControlKind
    let state: ControlState

    var body: some View {
        switch kind {
        case .primary:
            Pill().fill(.dazeAccent)
            Pill().fill(.dazeOnAccent.opacity(state.isPressed ? 0.24 : state.isHovered ? 0.14 : 0))
        case .secondary:
            Pill().fill(.dazeLane)
            Pill().fill(.dazeInk.opacity(state.isPressed ? 0.12 : state.isHovered ? 0.06 : 0))
        case .quiet:
            Pill().fill(.dazeInk.opacity(state.isPressed ? 0.12 : state.isHovered ? 0.06 : 0))
        case .danger:
            Pill().fill(.dazeDangerWash)
            Pill().fill(.dazeDanger.opacity(state.isPressed ? 0.16 : state.isHovered ? 0.08 : 0))
        }
    }
}

/// Compact horizontal icon-and-title label layout for pill controls.
struct PillLabelStyle: LabelStyle {
    func makeBody(configuration: Configuration) -> some View {
        HStack(spacing: 7) {
            configuration.icon
            configuration.title
        }
    }
}

extension ButtonStyle where Self == DazeButtonStyle {
    static var dazePrimary: DazeButtonStyle { .init(kind: .primary) }
    static var dazeSecondary: DazeButtonStyle { .init(kind: .secondary) }
    static var dazeQuiet: DazeButtonStyle { .init(kind: .quiet) }
    static var dazeIcon: DazeButtonStyle { .init(kind: .quiet, isIcon: true) }
    static var dazeSmall: DazeButtonStyle { .init(kind: .secondary, size: .small) }
    /// Full-width secondary button style.
    static var dazeWide: DazeButtonStyle { .init(kind: .secondary, fillsWidth: true) }
    static var dazeSmallIcon: DazeButtonStyle { .init(kind: .quiet, size: .small, isIcon: true) }
    /// Secondary button style with a trailing chevron for picker menus.
    static var dazeChoice: DazeButtonStyle { .init(kind: .secondary, opensChoices: true) }
}

/// Button style for controls on an event-colored surface: high-contrast fill for primary or
/// selected actions, and a raised tint for secondary ones.
struct EventButtonStyle: ButtonStyle {
    let palette: EventPalette
    var isMain = false
    var isSelected = false
    var fillsWidth = true
    var isIcon = false

    func makeBody(configuration: Configuration) -> some View {
        Face(configuration: configuration, style: self)
    }

    private struct Face: View {
        @Environment(\.isEnabled) private var isEnabled
        @Environment(\.colorSchemeContrast) private var contrast
        @State private var isHovered = false

        let configuration: Configuration
        let style: EventButtonStyle

        var body: some View {
            let palette = style.palette
            let isDark = style.isMain || style.isSelected
            let shade = configuration.isPressed ? 0.18 : isHovered && isEnabled ? 0.08 : 0
            Group {
                if style.isIcon {
                    configuration.label.labelStyle(.dazeIconOnly)
                } else {
                    configuration.label.labelStyle(PillLabelStyle()).onMacOneLine()
                }
            }
            .font(Theme.Typeface.text(13, .bold))
            .foregroundStyle(isDark ? .white : palette.text.color)
            .padding(.horizontal, style.isIcon ? 0 : 10)
            .padding(.vertical, 5)
            .frame(minWidth: Theme.Control.height, minHeight: Theme.Control.height)
            .frame(maxWidth: style.fillsWidth && !style.isIcon ? .infinity : nil)
            .background {
                if isDark {
                    Pill().fill(palette.text.color)
                    Pill().fill(.white.opacity(shade))
                } else {
                    if !style.isIcon { Pill().fill(palette.raised.color) }
                    Pill().fill(.black.opacity(shade))
                }
                if contrast == .increased, !style.isIcon {
                    Pill().strokeBorder(palette.text.color, lineWidth: 1.5)
                }
            }
            .opacity(isEnabled ? 1 : 0.5)
            .focusRing(Pill())
            .contentShape(Pill())
            .onHover { isHovered = $0 }
            .animation(Theme.Motion.hover, value: shade)
            .animation(Theme.Motion.hover, value: isDark)
            .pressEffect(configuration.isPressed)
        }
    }
}

extension View {
    /// Matches the macOS keyboard focus ring to `shape`; no-op on iOS.
    func focusRing(_ shape: some Shape) -> some View {
        #if os(macOS)
            contentShape(.focusEffect, shape)
        #else
            self
        #endif
    }

    /// Keeps labels single-line on macOS while allowing wrapping on iOS for large text sizes.
    @ViewBuilder func onMacOneLine() -> some View {
        #if os(macOS)
            lineLimit(1).fixedSize(horizontal: true, vertical: false)
        #else
            multilineTextAlignment(.center)
        #endif
    }
}
