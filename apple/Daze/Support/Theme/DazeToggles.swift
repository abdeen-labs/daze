import SwiftUI

/// Pill-shaped switch style: accent-filled when on, outlined when off.
struct DazeSwitchStyle: ToggleStyle {
    /// When true, renders the label leading and the switch trailing.
    var showsLabel = true
    /// Extra hit-target padding around a standalone switch.
    private var reach: CGFloat { showsLabel ? 0 : 10 }

    func makeBody(configuration: Configuration) -> some View {
        Button {
            // Animate toggle changes because dependent form rows may appear or disappear.
            Theme.Motion.run { configuration.isOn.toggle() }
        } label: {
            HStack(spacing: Theme.Space.l) {
                if showsLabel {
                    configuration.label
                    Spacer(minLength: 0)
                }
                SwitchFace(isOn: configuration.isOn)
            }
            .padding(reach)
            .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .padding(-reach)
        .focusRing(Pill())
        .motion(Theme.Motion.slide, value: configuration.isOn)
        .accessibilityRepresentation {
            Toggle(isOn: configuration.$isOn) { configuration.label }
        }
    }
}

private struct SwitchFace: View {
    @Environment(\.isEnabled) private var isEnabled

    let isOn: Bool

    var body: some View {
        let knob = isOn ? Theme.Switch.knob : Theme.Switch.restingKnob
        Circle()
            .fill(isOn ? .dazeOnAccent : .dazeMuted)
            .frame(width: knob, height: knob)
            .padding(.horizontal, (Theme.Switch.size.height - knob) / 2)
            .frame(
                width: Theme.Switch.size.width, height: Theme.Switch.size.height,
                alignment: isOn ? .trailing : .leading)
            .background {
                if isOn {
                    Pill().fill(.dazeAccent)
                } else {
                    Pill().strokeBorder(.dazeMuted, lineWidth: Theme.Switch.line)
                }
            }
            .opacity(isEnabled ? 1 : 0.42)
    }
}

/// Circle that fills from its center when checked.
struct CheckFace<Line: ShapeStyle, Fill: ShapeStyle, Mark: ShapeStyle>: View {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    let isOn: Bool
    let line: Line
    let lineWidth: CGFloat
    let fill: Fill
    let mark: Mark
    let markSize: CGFloat

    var body: some View {
        let rest: CGFloat = reduceMotion ? 1 : 0.4
        ZStack {
            Circle().strokeBorder(line, lineWidth: lineWidth).opacity(isOn ? 0 : 1)
            Circle().fill(fill).scaleEffect(isOn ? 1 : rest).opacity(isOn ? 1 : 0)
            Icon(.check, size: markSize).foregroundStyle(mark)
                .scaleEffect(isOn ? 1 : rest).opacity(isOn ? 1 : 0)
        }
        .animation(Theme.Motion.appear, value: isOn)
    }
}

/// Minimal button style applying only the press feedback effect.
struct PressStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label.pressEffect(configuration.isPressed)
    }
}

/// Circular checkbox style placed before its label.
struct DazeCheckStyle: ToggleStyle {
    @ScaledMetric(relativeTo: .body) private var size: CGFloat = 20

    /// Set to `false` when an adjacent view already provides the visible label.
    var showsLabel = true

    func makeBody(configuration: Configuration) -> some View {
        Button {
            // Animate toggle changes because dependent form rows may appear or disappear.
            Theme.Motion.run { configuration.isOn.toggle() }
        } label: {
            HStack(spacing: 9) {
                CheckFace(
                    isOn: configuration.isOn, line: .dazeMuted, lineWidth: Theme.Switch.line,
                    fill: .dazeAccent, mark: .dazeOnAccent, markSize: 12)
                    .frame(width: size, height: size)
                if showsLabel { configuration.label }
            }
            .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .focusRing(.rect(cornerRadius: 10))
        .accessibilityRepresentation {
            Toggle(isOn: configuration.$isOn) { configuration.label }
        }
    }
}

extension ToggleStyle where Self == DazeSwitchStyle {
    static var dazeSwitch: DazeSwitchStyle { .init() }
    static var dazeBareSwitch: DazeSwitchStyle { .init(showsLabel: false) }
}

extension ToggleStyle where Self == DazeCheckStyle {
    static var dazeCheck: DazeCheckStyle { .init() }
}

/// Pill toggle style for calendars: filled when visible, outlined when hidden.
struct CalendarPillStyle: ToggleStyle {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast

    let hex: String

    func makeBody(configuration: Configuration) -> some View {
        let palette = EventPalette(hex: hex, colorScheme, contrast)
        Button {
            // Animate toggle changes because dependent form rows may appear or disappear.
            Theme.Motion.run { configuration.isOn.toggle() }
        } label: {
            configuration.label
                .font(Theme.Typeface.strong)
                .lineLimit(1)
                .truncationMode(.tail)
                .foregroundStyle(
                    configuration.isOn ? AnyShapeStyle(palette.text.color) : AnyShapeStyle(.dazeMuted))
                .padding(.horizontal, 13)
                .frame(minHeight: Theme.Control.pill)
                .background {
                    Pill().strokeBorder(palette.mark.color, lineWidth: Theme.Event.outline)
                        .opacity(configuration.isOn ? 0 : 1)
                    Pill().fill(palette.fill.color).opacity(configuration.isOn ? 1 : 0)
                }
                .contentShape(Pill())
                .animation(Theme.Motion.hover, value: configuration.isOn)
        }
        .buttonStyle(PressStyle())
        .focusRing(Pill())
        .accessibilityRepresentation {
            Toggle(isOn: configuration.$isOn) { configuration.label }
        }
    }
}

/// Circular color indicator for a calendar.
struct CalendarDot: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast
    @ScaledMetric(relativeTo: .body) private var scale: CGFloat = 1

    let hex: String
    var size: CGFloat = 11
    var isHollow = false

    var body: some View {
        let color = EventPalette(hex: hex, colorScheme, contrast).mark.color
        Group {
            if isHollow {
                Circle().strokeBorder(color, lineWidth: size * 0.25)
            } else {
                Circle().fill(color)
            }
        }
        .frame(width: size * scale, height: size * scale)
        .alignmentGuide(.firstTextBaseline) { $0.height * 0.92 }
        .accessibilityHidden(true)
    }
}
