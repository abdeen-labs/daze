import SwiftUI

/// Brand accent colors referenced directly by asset name so today indicators stay consistent
/// regardless of the user's System Settings accent color, while standard controls follow the system.
nonisolated extension ShapeStyle where Self == Color {
    /// Fill behind white text, such as today's day badge.
    static var dazeAccent: Color { Color("AccentColor") }
    /// Text and thin lines on the window background. Lighter than `dazeAccent` in dark mode.
    static var dazeAccentInk: Color { Color("AccentInk") }
}

/// Grid line stroke styles for month and time grids, ordered from strongest to faintest.
struct GridLineStyle: ShapeStyle {
    fileprivate let opacity: Double
    fileprivate let increasedOpacity: Double

    func resolve(in environment: EnvironmentValues) -> Color {
        .primary.opacity(
            environment.colorSchemeContrast == .increased ? increasedOpacity : opacity)
    }
}

nonisolated extension ShapeStyle where Self == GridLineStyle {
    /// Divider between the time grid and header above it.
    static var gridEdge: GridLineStyle { .init(opacity: 0.16, increasedOpacity: 0.5) }
    /// Hour lines and month week rows.
    static var gridRow: GridLineStyle { .init(opacity: 0.11, increasedOpacity: 0.4) }
    /// Day column dividers.
    static var gridColumn: GridLineStyle { .init(opacity: 0.06, increasedOpacity: 0.3) }
}

/// Subtle background tint distinguishing day states.
struct DayWash: ShapeStyle {
    enum Kind {
        case plain, weekend, today, selected, selectedInactive
    }

    let kind: Kind

    func resolve(in environment: EnvironmentValues) -> Color {
        let dark = environment.colorScheme == .dark
        return switch kind {
        case .plain: .clear
        case .weekend: .primary.opacity(dark ? 0.025 : 0.02)
        case .today: .dazeAccentInk.opacity(dark ? 0.035 : 0.03)
        case .selected: .dazeAccentInk.opacity(dark ? 0.1 : 0.08)
        case .selectedInactive: .primary.opacity(0.07)
        }
    }
}

nonisolated extension ShapeStyle where Self == DayWash {
    static func dayWash(_ kind: DayWash.Kind) -> DayWash { DayWash(kind: kind) }
}
