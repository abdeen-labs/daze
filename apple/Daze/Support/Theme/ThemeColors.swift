import SwiftUI

/// Daze's colors for one look, light or dark. Everything on screen that isn't an event is drawn
/// from these.
nonisolated struct DazePalette: Equatable, Sendable {
    /// Text.
    let ink: RGB
    /// Text that matters less.
    let muted: RGB
    /// Text that is barely needed, such as the days of a neighboring month.
    let faint: RGB
    let window: RGB
    /// Day columns, fields, and buttons at rest.
    let lane: RGB
    /// Today's column and the agenda.
    let today: RGB
    /// Cards, menus, and pickers.
    let card: RGB
    let line: RGB
    let accent: RGB
    let onAccent: RGB
    let danger: RGB

    init(_ look: DazeLook, dark: Bool, increasedContrast: Bool) {
        let accent = look.accent
        if dark {
            let base = RGB(hex: "#17191A")
            let lift = look.isTinted ? 0.07 : 0
            window = base.mixed(with: accent.dark, lift)
            lane = RGB(hex: "#1F2123").mixed(with: accent.dark, lift)
            today = RGB(hex: "#1F2123").mixed(with: accent.dark, 0.13)
            card = RGB(hex: "#282B2D").mixed(with: accent.dark, lift)
            ink = RGB(hex: "#F1F2EF")
            muted = RGB(hex: increasedContrast ? "#DCE0DD" : "#ACB1AE")
            faint = RGB(hex: increasedContrast ? "#A0A5A2" : "#767B78")
            line = RGB(hex: increasedContrast ? "#8A908D" : "#34383A").mixed(with: accent.dark, lift)
            self.accent = accent.dark
            onAccent = base
            danger = RGB(hex: "#FF9A80")
        } else {
            let tint = accent.tint
            window = look.isTinted ? tint : .white
            lane = look.isTinted ? tint.mixed(with: .white, 0.48) : RGB(hex: "#F5F5F3")
            today = tint.mixed(with: .white, look.isTinted ? 0.9 : 0.52)
            card = look.isTinted ? tint.mixed(with: .white, 0.9) : .white
            ink = RGB(hex: "#1B1D1C")
            muted = RGB(hex: increasedContrast ? "#3C403E" : look.isTinted ? "#565B58" : "#666B68")
            faint = RGB(hex: increasedContrast ? "#5B605D" : "#9A9F9B")
            line =
                increasedContrast
                ? RGB(hex: "#6E7370") : look.isTinted ? tint.mixed(with: .black, 0.15) : RGB(hex: "#E7E7E3")
            self.accent = increasedContrast ? accent.light.mixed(with: .black, 0.25) : accent.light
            onAccent = .white
            danger = RGB(hex: increasedContrast ? "#8C2110" : "#B3301A")
        }
    }

    init(_ environment: EnvironmentValues) {
        self.init(
            environment.dazeLook, dark: environment.colorScheme == .dark,
            increasedContrast: environment.colorSchemeContrast == .increased)
    }
}

/// One of Daze's colors, or a mix of two, worked out where it is drawn.
nonisolated struct DazeColor: ShapeStyle {
    fileprivate let color: @Sendable (DazePalette) -> RGB

    func resolve(in environment: EnvironmentValues) -> Color {
        color(DazePalette(environment)).color
    }
}

nonisolated extension ShapeStyle where Self == DazeColor {
    static var dazeInk: DazeColor { .init { $0.ink } }
    static var dazeMuted: DazeColor { .init { $0.muted } }
    static var dazeFaint: DazeColor { .init { $0.faint } }
    static var dazeWindow: DazeColor { .init { $0.window } }
    static var dazeLane: DazeColor { .init { $0.lane } }
    static var dazeToday: DazeColor { .init { $0.today } }
    static var dazeCard: DazeColor { .init { $0.card } }
    static var dazeLine: DazeColor { .init { $0.line } }
    static var dazeAccent: DazeColor { .init { $0.accent } }
    /// Text and symbols on `dazeAccent`.
    static var dazeOnAccent: DazeColor { .init { $0.onAccent } }
    static var dazeDanger: DazeColor { .init { $0.danger } }
    /// Behind text in `dazeDanger`.
    static var dazeDangerWash: DazeColor { .init { $0.window.mixed(with: $0.danger, 0.13) } }
    /// Behind something chosen or pointed at, on a card.
    static var dazeHighlight: DazeColor { .init { $0.card.mixed(with: $0.accent, 0.12) } }
    /// The same in the agenda.
    static var dazeTodayHighlight: DazeColor { .init { $0.today.mixed(with: $0.accent, 0.1) } }
}
