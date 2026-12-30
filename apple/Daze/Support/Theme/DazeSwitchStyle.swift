import SwiftUI

/// Custom switch style with rounded-square corners matching calendar swatches. Label is rendered by its container row.
struct DazeSwitchStyle: ToggleStyle {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func makeBody(configuration: Configuration) -> some View {
        Button {
            configuration.isOn.toggle()
        } label: {
            configuration.label
        }
        .buttonStyle(Track(isOn: configuration.isOn))
        .animation(reduceMotion ? nil : Theme.Motion.slide, value: configuration.isOn)
        .accessibilityRepresentation {
            Toggle(isOn: configuration.$isOn) { configuration.label }
        }
    }

    private struct Track: ButtonStyle {
        let isOn: Bool

        func makeBody(configuration: Configuration) -> some View {
            Hovering(isOn: isOn, isPressed: configuration.isPressed)
        }
    }

    private struct Hovering: View {
        @State private var isHovered = false

        let isOn: Bool
        let isPressed: Bool

        var body: some View {
            SwitchFace(
                state: ControlState(
                    isHovered: isHovered, isPressed: isPressed, isSelected: isOn))
                .onHover { isHovered = $0 }
        }
    }
}

struct SwitchFace: View {
    @Environment(\.isEnabled) private var isEnabled
    @Environment(\.colorSchemeContrast) private var contrast

    /// Selected is on.
    let state: ControlState

    var body: some View {
        let track = RoundedRectangle(cornerRadius: Theme.Switch.radius)
        let shade = state.isPressed ? 0.16 : state.isHovered ? 0.08 : 0
        RoundedRectangle(cornerRadius: Theme.Switch.knobRadius)
            .fill(.white)
            .shadow(color: .black.opacity(0.25), radius: 1, y: 0.5)
            .frame(width: Theme.Switch.knob, height: Theme.Switch.knob)
            .padding(Theme.Switch.inset)
            .frame(
                width: Theme.Switch.size.width, height: Theme.Switch.size.height,
                alignment: state.isSelected ? .trailing : .leading)
            .background {
                if state.isSelected {
                    track.fill(.dazeAccent)
                    track.fill(.black.opacity(shade))
                } else {
                    track.fill(.primary.opacity(0.2 + shade))
                }
                if contrast == .increased { track.strokeBorder(.primary.opacity(0.55)) }
            }
            .opacity(isEnabled ? 1 : 0.4)
            .focusRing(track)
            // Expand the clickable hit target slightly around the track.
            .padding(Theme.Space.xs)
            .contentShape(.interaction, .rect)
    }
}

extension ToggleStyle where Self == DazeSwitchStyle {
    static var dazeSwitch: DazeSwitchStyle { .init() }
}

/// Toggle button style for selecting days of the week.
struct DazeDayToggleStyle: ToggleStyle {
    func makeBody(configuration: Configuration) -> some View {
        Button {
            configuration.isOn.toggle()
        } label: {
            configuration.label.frame(width: Theme.Editor.dayWidth)
        }
        .buttonStyle(
            DazeButtonStyle(
                kind: configuration.isOn ? .primary : .secondary, size: .small, isIcon: true))
        .accessibilityRepresentation {
            Toggle(isOn: configuration.$isOn) { configuration.label }
        }
    }
}
