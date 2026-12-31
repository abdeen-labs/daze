import SwiftUI

/// User-selectable accent color used for primary controls, today indicators, and the current-time
/// line.
nonisolated enum DazeAccent: String, CaseIterable, Identifiable, Sendable {
    case forest, ink, cobalt, plum, berry, tomato

    var id: Self { self }

    var name: LocalizedStringResource {
        switch self {
        case .forest: "Forest"
        case .ink: LocalizedStringResource("Ink", comment: "An accent color: near black.")
        case .cobalt: "Cobalt"
        case .plum: "Plum"
        case .berry: "Berry"
        case .tomato: "Tomato"
        }
    }

    /// Light-mode accent color (used as background for white text and as accent foreground).
    var light: RGB {
        switch self {
        case .forest: RGB(hex: "#23523A")
        case .ink: RGB(hex: "#222426")
        case .cobalt: RGB(hex: "#2C4BD0")
        case .plum: RGB(hex: "#62307A")
        case .berry: RGB(hex: "#AB2553")
        case .tomato: RGB(hex: "#B63616")
        }
    }

    /// Dark-mode accent color (paired with dark foreground text).
    var dark: RGB {
        switch self {
        case .forest: RGB(hex: "#A9DCB0")
        case .ink: RGB(hex: "#EEEEEA")
        case .cobalt: RGB(hex: "#A9BCFF")
        case .plum: RGB(hex: "#DCB5EE")
        case .berry: RGB(hex: "#FFB0C6")
        case .tomato: RGB(hex: "#FFB199")
        }
    }

    /// Soft tint used for today's column, the agenda sidebar, and tinted window backgrounds.
    var tint: RGB {
        switch self {
        case .forest: RGB(hex: "#DBE5C9")
        case .ink: RGB(hex: "#E3E3DE")
        case .cobalt: RGB(hex: "#D9E0F8")
        case .plum: RGB(hex: "#E8DCF0")
        case .berry: RGB(hex: "#F6DBE2")
        case .tomato: RGB(hex: "#F9DDD1")
        }
    }
}

/// Active appearance configuration from which semantic `DazePalette` colors are derived.
nonisolated struct DazeLook: Equatable, Sendable {
    var accent = DazeAccent.forest
    /// Tints the window background with the accent shade instead of a neutral surface.
    var isTinted = false
}

nonisolated extension EnvironmentValues {
    @Entry var dazeLook = DazeLook()
}

/// Persisted device-local appearance preferences.
@Observable
final class AppearanceSettings {
    enum Theme: String, CaseIterable, Sendable {
        case system, light, dark

        var name: LocalizedStringResource {
            switch self {
            case .system: "Match system"
            case .light: "Light"
            case .dark: "Dark"
            }
        }

        var colorScheme: ColorScheme? {
            switch self {
            case .system: nil
            case .light: .light
            case .dark: .dark
            }
        }
    }

    var accent: DazeAccent { didSet { defaults.set(accent.rawValue, forKey: Self.accentKey) } }
    var isTinted: Bool { didSet { defaults.set(isTinted, forKey: Self.tintKey) } }
    var theme: Theme {
        didSet {
            defaults.set(theme.rawValue, forKey: Self.themeKey)
            applyTheme()
        }
    }

    @ObservationIgnored private let defaults: UserDefaults

    init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        accent = defaults.string(forKey: Self.accentKey).flatMap(DazeAccent.init) ?? .forest
        isTinted = defaults.bool(forKey: Self.tintKey)
        theme = defaults.string(forKey: Self.themeKey).flatMap(Theme.init) ?? .system
    }

    var look: DazeLook { DazeLook(accent: accent, isTinted: isTinted) }

    /// Applies the color scheme app-wide on macOS (including menus and alerts); iOS uses
    /// `preferredColorScheme` via `LookModifier`.
    func applyTheme() {
        #if os(macOS)
            NSApplication.shared.appearance =
                switch theme {
                case .system: nil
                case .light: NSAppearance(named: .aqua)
                case .dark: NSAppearance(named: .darkAqua)
                }
        #endif
    }

    private static let accentKey = "Accent"
    private static let tintKey = "TintedWindow"
    private static let themeKey = "Theme"
}

extension View {
    /// Applies Daze typography, semantic foreground styles, tint, and `dazeLook` environment.
    /// Attach once at each window, sheet, or panel root.
    func dazeLook(_ settings: AppearanceSettings) -> some View {
        modifier(LookModifier(settings: settings))
    }
}

private struct LookModifier: ViewModifier {
    let settings: AppearanceSettings

    func body(content: Content) -> some View {
        content
            .font(Theme.Typeface.body)
            .foregroundStyle(.dazeInk, .dazeMuted, .dazeFaint)
            .tint(DazeColor.dazeAccent)
            .environment(\.dazeLook, settings.look)
            // Views that only scroll up and down must not move sideways under a swipe.
            .scrollBounceBehavior(.basedOnSize, axes: .horizontal)
            #if os(iOS)
                .preferredColorScheme(settings.theme.colorScheme)
            #endif
    }
}
