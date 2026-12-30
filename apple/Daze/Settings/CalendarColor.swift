import Foundation

/// The colors offered for a calendar. They are far enough apart to tell calendars from each
/// other, in light and in dark mode.
nonisolated struct CalendarColor: Identifiable, Equatable, Sendable {
    let hex: String
    let name: LocalizedStringResource

    var id: String { hex }

    static let palette: [CalendarColor] = [
        CalendarColor(hex: "#1A73E8", name: "Blue"),
        CalendarColor(hex: "#33B679", name: "Green"),
        CalendarColor(hex: "#F4511E", name: "Orange"),
        CalendarColor(hex: "#8E24AA", name: "Purple"),
        CalendarColor(hex: "#D50000", name: "Red"),
        CalendarColor(hex: "#F6BF26", name: "Yellow"),
        CalendarColor(hex: "#00897B", name: "Teal"),
        CalendarColor(hex: "#D81B60", name: "Pink"),
        CalendarColor(hex: "#3F51B5", name: "Indigo"),
        CalendarColor(hex: "#795548", name: "Brown"),
        CalendarColor(hex: "#616161", name: "Gray"),
    ]

    func matches(_ hex: String) -> Bool {
        self.hex.caseInsensitiveCompare(hex) == .orderedSame
    }

    /// The first color no calendar has yet, or the first of all.
    static func unused(among used: [String]) -> CalendarColor {
        palette.first { color in !used.contains(where: color.matches) } ?? palette[0]
    }

    /// `#RRGGBB` for sRGB components, which are clamped to 0 through 1.
    static func hex(red: Double, green: Double, blue: Double) -> String {
        "#"
            + [red, green, blue].map { component in
                let byte = Int((min(max(component, 0), 1) * 255).rounded())
                let digits = String(byte, radix: 16, uppercase: true)
                return digits.count == 1 ? "0" + digits : digits
            }.joined()
    }
}
