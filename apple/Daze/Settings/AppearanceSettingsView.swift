import DazeFFI
import SwiftUI

/// How Daze looks on this device.
struct AppearanceSettingsView: View {
    @Bindable var settings: AppearanceSettings

    var body: some View {
        Form {
            LookPreview()
            LabeledContent("Accent") { AccentPicker(selection: $settings.accent) }
            LabeledContent("Background") {
                SegmentedChoice(
                    label: "Background", selection: $settings.isTinted, choices: [false, true]
                ) { $0 ? Text("Tinted") : Text("Plain") }
            }
            LabeledContent("Theme") {
                SegmentedChoice(
                    label: "Theme", selection: $settings.theme,
                    choices: AppearanceSettings.Theme.allCases
                ) { Text($0.name) }
            }
        }
        .formStyle(.daze)
    }
}

private struct AccentPicker: View {
    @Binding var selection: DazeAccent

    var body: some View {
        HStack(spacing: Theme.Space.xs) {
            ForEach(DazeAccent.allCases) { AccentSwatch(accent: $0, selection: $selection) }
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Accent")
    }
}

private struct AccentSwatch: View {
    @Environment(\.colorScheme) private var colorScheme

    let accent: DazeAccent
    @Binding var selection: DazeAccent

    var body: some View {
        let isSelected = accent == selection
        let color = (colorScheme == .dark ? accent.dark : accent.light).color
        Button {
            selection = accent
        } label: {
            Circle()
                .fill(color)
                .padding(isSelected ? 5 : 3)
                .overlay {
                    if isSelected { Circle().strokeBorder(color, lineWidth: 2) }
                }
                .frame(width: Self.size, height: Self.size)
                .contentShape(.circle)
        }
        .buttonStyle(.plain)
        .focusRing(.circle)
        .help(Text(accent.name))
        .accessibilityLabel(Text(accent.name))
        .accessibilityAddTraits(isSelected ? .isSelected : [])
    }

    #if os(macOS)
        private static let size: CGFloat = 30
    #else
        private static let size: CGFloat = 40
    #endif
}

/// A bit of the calendar in the look that is chosen.
private struct LookPreview: View {
    private struct Sample {
        let title: LocalizedStringResource
        let hex: String
        let top: CGFloat
        let height: CGFloat
    }

    var body: some View {
        HStack(alignment: .top, spacing: Theme.Grid.gap) {
            #if os(macOS)
                VStack(alignment: .leading, spacing: 9) {
                    Pill().fill(.dazeInk).frame(width: 62, height: 9)
                    Pill().fill(.dazeAccent).frame(width: 48, height: 6)
                    line("#1A73E8", 58).padding(.top, Theme.Space.s)
                    line("#33B679", 40)
                    line("#F6BF26", 52)
                }
                .padding(Theme.Space.xl)
                .frame(width: 112, height: Self.height, alignment: .topLeading)
                .background(.dazeToday)
            #endif
            lane([Sample(title: "Design review", hex: "#1A73E8", top: 26, height: 44)])
            lane(
                [
                    Sample(title: "Planning", hex: "#33B679", top: 14, height: 38),
                    Sample(title: "Lunch with Sam", hex: "#F6BF26", top: 86, height: 38),
                ], isToday: true)
            lane([Sample(title: "Climbing", hex: "#8E24AA", top: 58, height: 52)])
        }
        #if os(macOS)
            .padding(.trailing, Theme.Space.l)
        #else
            .padding(.horizontal, Theme.Space.l)
        #endif
        .frame(height: Self.height)
        .background(.dazeWindow)
        .clipShape(.rect(cornerRadius: Theme.Radius.card))
        .overlay {
            RoundedRectangle(cornerRadius: Theme.Radius.card).strokeBorder(.dazeLine, lineWidth: 1)
        }
        .padding(.bottom, Theme.Space.s)
        .accessibilityHidden(true)
    }

    private static let height: CGFloat = 158

    #if os(macOS)
        private func line(_ hex: String, _ width: CGFloat) -> some View {
            HStack(spacing: 7) {
                CalendarDot(hex: hex, size: 8)
                Pill().fill(.dazeInk.opacity(0.3)).frame(width: width, height: 5)
            }
        }
    #endif

    private func lane(_ samples: [Sample], isToday: Bool = false) -> some View {
        ZStack(alignment: .topLeading) {
            UnevenRoundedRectangle(
                topLeadingRadius: Theme.Radius.lane, topTrailingRadius: Theme.Radius.lane
            )
            .fill(isToday ? .dazeToday : .dazeLane)
            if isToday {
                Pill().fill(.dazeAccent).frame(height: Theme.Grid.nowLine).offset(y: 70)
            }
            ForEach(samples, id: \.hex) { sample in
                EventBlock(
                    title: String(localized: sample.title), hex: sample.hex, treatment: .normal,
                    time: "", isSelected: false, height: sample.height
                )
                .frame(height: sample.height)
                .padding(.horizontal, 3)
                .offset(y: sample.top)
            }
        }
        .padding(.top, Theme.Space.l)
        .frame(maxWidth: .infinity)
    }
}
