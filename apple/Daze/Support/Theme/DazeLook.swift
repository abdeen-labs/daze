import SwiftUI

/// The color Daze uses for buttons, today, and the current time. The user picks it in settings.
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

    /// Behind white text in light mode, and the text itself.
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

    /// The same in dark mode, where dark text goes on it.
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

    /// The light shade of today's column, the agenda, and tinted windows.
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

/// How the user wants Daze to look, beyond light and dark. Every Daze color is worked out from it.
nonisolated struct DazeLook: Equatable, Sendable {
    var accent = DazeAccent.forest
    /// The window has a light shade of the accent instead of white.
    var isTinted = false
}

nonisolated extension EnvironmentValues {
    @Entry var dazeLook = DazeLook()
}

/// The appearance settings, kept on this device.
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

    /// On the Mac this covers every window at once, menus and alerts included. The iPhone gets
    /// `preferredColorScheme` instead.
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
    /// Puts Daze's font, colors, and text styles on everything inside. Each window, sheet, and
    /// panel needs it once, at its root.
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
            #if os(iOS)
                .preferredColorScheme(settings.theme.colorScheme)
            #endif
    }
}
