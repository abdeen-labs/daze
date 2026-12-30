import SwiftUI

/// Pill-shaped switch style: accent-filled when on, outlined when off.
struct DazeSwitchStyle: ToggleStyle {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    /// When true, renders the label leading and the switch trailing.
    var showsLabel = true

    func makeBody(configuration: Configuration) -> some View {
        Button {
            configuration.isOn.toggle()
        } label: {
            HStack(spacing: Theme.Space.l) {
                if showsLabel {
                    configuration.label
                    Spacer(minLength: 0)
                }
                SwitchFace(isOn: configuration.isOn)
            }
            .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .focusRing(Pill())
        .animation(reduceMotion ? nil : Theme.Motion.slide, value: configuration.isOn)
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

/// Circular checkbox style placed before its label.
struct DazeCheckStyle: ToggleStyle {
    @ScaledMetric(relativeTo: .body) private var size: CGFloat = 20

    /// Set to `false` when an adjacent view already provides the visible label.
    var showsLabel = true

    func makeBody(configuration: Configuration) -> some View {
        Button {
            configuration.isOn.toggle()
        } label: {
            HStack(spacing: 9) {
                ZStack {
                    if configuration.isOn {
                        Circle().fill(.dazeAccent)
                        Icon(.check, size: 12).foregroundStyle(.dazeOnAccent)
                    } else {
                        Circle().strokeBorder(.dazeMuted, lineWidth: Theme.Switch.line)
                    }
                }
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
            configuration.isOn.toggle()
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
                    if configuration.isOn {
                        Pill().fill(palette.fill.color)
                    } else {
                        Pill().strokeBorder(palette.mark.color, lineWidth: Theme.Event.outline)
                    }
                }
                .contentShape(Pill())
        }
        .buttonStyle(.plain)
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
