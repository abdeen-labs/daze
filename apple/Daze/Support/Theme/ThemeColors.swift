import SwiftUI

/// The app's vermilion, from its icon. These name the asset directly, so today and the
/// current time look the same whatever accent color the person chose in System Settings;
/// system controls keep following that choice.
nonisolated extension ShapeStyle where Self == Color {
    /// Behind white text, such as today's number.
    static var dazeAccent: Color { Color("AccentColor") }
    /// Text and thin lines on the window's background. Lighter than `dazeAccent` in dark mode.
    static var dazeAccentInk: Color { Color("AccentInk") }
}

/// The lines of the month and time grids, from strongest to faintest.
struct GridLineStyle: ShapeStyle {
    fileprivate let opacity: Double
    fileprivate let increasedOpacity: Double

    func resolve(in environment: EnvironmentValues) -> Color {
        .primary.opacity(
            environment.colorSchemeContrast == .increased ? increasedOpacity : opacity)
    }
}

nonisolated extension ShapeStyle where Self == GridLineStyle {
    /// Between the time grid and what is above it.
    static var gridEdge: GridLineStyle { .init(opacity: 0.16, increasedOpacity: 0.5) }
    /// Hours, and the weeks of a month.
    static var gridRow: GridLineStyle { .init(opacity: 0.11, increasedOpacity: 0.4) }
    /// Between days.
    static var gridColumn: GridLineStyle { .init(opacity: 0.06, increasedOpacity: 0.3) }
}

/// The barely visible shading that sets some days apart.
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
