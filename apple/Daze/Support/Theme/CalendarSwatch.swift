import SwiftUI

/// The tuned colors behind each calendar color the app offers. The engine stores one color
/// per calendar; that color is the key here, so a stored calendar keeps its color while the
/// values drawn for it can be tuned. A color that isn't listed is derived in `EventPalette`.
nonisolated struct CalendarSwatch: Equatable, Sendable {
    struct Tones: Equatable, Sendable {
        /// Full strength: bars, dots and borders on the window's background.
        let bar: RGB
        /// Soft, behind an event's title.
        let fill: RGB
        /// The title on `fill`.
        let text: RGB

        init(bar: String, fill: String, text: String) {
            self.bar = RGB(hex: bar)
            self.fill = RGB(hex: fill)
            self.text = RGB(hex: text)
        }
    }

    let light: Tones
    let dark: Tones

    static func named(_ hex: String) -> CalendarSwatch? {
        all[hex.uppercased()]
    }

    private static let all: [String: CalendarSwatch] = [
        // Blue
        "#1A73E8": CalendarSwatch(
            light: .init(bar: "#2B7AD6", fill: "#DDEBFE", text: "#10335D"),
            dark: .init(bar: "#64A1EE", fill: "#1E3758", text: "#DFEDFF")),
        // Green
        "#33B679": CalendarSwatch(
            light: .init(bar: "#249057", fill: "#D1F4DC", text: "#003E20"),
            dark: .init(bar: "#5BC083", fill: "#154027", text: "#DAF3E1")),
        // Orange
        "#F4511E": CalendarSwatch(
            light: .init(bar: "#DC701C", fill: "#FFE3D4", text: "#522401"),
            dark: .init(bar: "#F39254", fill: "#532A0E", text: "#FEE6D8")),
        // Purple
        "#8E24AA": CalendarSwatch(
            light: .init(bar: "#9550BB", fill: "#F3E2FE", text: "#412452"),
            dark: .init(bar: "#BB83DD", fill: "#422C4F", text: "#F3E5FD")),
        // Red
        "#D50000": CalendarSwatch(
            light: .init(bar: "#CF3546", fill: "#FFE2E1", text: "#561D20"),
            dark: .init(bar: "#EA696E", fill: "#542728", text: "#FEE4E3")),
        // Yellow
        "#F6BF26": CalendarSwatch(
            light: .init(bar: "#B68B05", fill: "#FCE7BA", text: "#413001"),
            dark: .init(bar: "#ECBD4A", fill: "#54400E", text: "#F6EAD1")),
        // Teal
        "#00897B": CalendarSwatch(
            light: .init(bar: "#0A8C89", fill: "#C6F4F2", text: "#003B3A"),
            dark: .init(bar: "#51BFBB", fill: "#03403E", text: "#D2F3F1")),
        // Pink
        "#D81B60": CalendarSwatch(
            light: .init(bar: "#D14693", fill: "#FFE0ED", text: "#511D39"),
            dark: .init(bar: "#EC7DB5", fill: "#50273B", text: "#FFE2EE")),
        // Indigo
        "#3F51B5": CalendarSwatch(
            light: .init(bar: "#5658C8", fill: "#E4E8FE", text: "#2A2C5D"),
            dark: .init(bar: "#858EED", fill: "#2F3358", text: "#E6EAFE")),
        // Brown
        "#795548": CalendarSwatch(
            light: .init(bar: "#7F5A3C", fill: "#F7E6D8", text: "#442D19"),
            dark: .init(bar: "#AE8A6D", fill: "#453223", text: "#F5E8DF")),
        // Gray
        "#616161": CalendarSwatch(
            light: .init(bar: "#6D7279", fill: "#E7EAED", text: "#303338"),
            dark: .init(bar: "#9A9FA6", fill: "#34373B", text: "#E9EBEE")),
    ]
}
