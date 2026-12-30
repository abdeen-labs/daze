import SwiftUI

/// Linear-friendly sRGB color used for contrast calculations on event chips.
nonisolated struct RGB: Equatable, Sendable {
    var red: Double
    var green: Double
    var blue: Double

    static let white = RGB(red: 1, green: 1, blue: 1)
    static let black = RGB(red: 0, green: 0, blue: 0)
    static let gray = RGB(red: 0.55, green: 0.55, blue: 0.57)

    init(red: Double, green: Double, blue: Double) {
        self.red = red
        self.green = green
        self.blue = blue
    }

    /// Parses `#RRGGBB`, falling back to `.gray` for invalid input.
    init(hex: String) {
        guard hex.count == 7, hex.first == "#", let value = UInt32(hex.dropFirst(), radix: 16)
        else {
            self = .gray
            return
        }
        red = Double(value >> 16 & 0xFF) / 255
        green = Double(value >> 8 & 0xFF) / 255
        blue = Double(value & 0xFF) / 255
    }

    var color: Color {
        Color(.sRGB, red: red, green: green, blue: blue)
    }

    /// Linearly interpolates toward `other` by `amount` (0...1).
    func mixed(with other: RGB, _ amount: Double) -> RGB {
        RGB(
            red: red + (other.red - red) * amount,
            green: green + (other.green - green) * amount,
            blue: blue + (other.blue - blue) * amount)
    }

    /// WCAG relative luminance.
    var luminance: Double {
        func linear(_ value: Double) -> Double {
            value <= 0.04045 ? value / 12.92 : pow((value + 0.055) / 1.055, 2.4)
        }
        return 0.2126 * linear(red) + 0.7152 * linear(green) + 0.0722 * linear(blue)
    }

    /// WCAG contrast ratio, 1 to 21.
    func contrast(with other: RGB) -> Double {
        let (a, b) = (luminance, other.luminance)
        return (max(a, b) + 0.05) / (min(a, b) + 0.05)
    }

    /// Interpolates toward `target` until reaching `ratio` against `background`.
    func moved(toward target: RGB, untilContrast ratio: Double, on background: RGB) -> RGB {
        for step in 0...20 {
            let candidate = mixed(with: target, Double(step) / 20)
            if candidate.contrast(with: background) >= ratio { return candidate }
        }
        return target
    }
}

/// Resolved colors for rendering an event. `CalendarTone` normalizes the base fill; derived tones
/// maintain text contrast across light mode, dark mode, and Increase Contrast.
nonisolated struct EventPalette: Equatable, Sendable {
    /// Primary fill for confirmed events, selected events, and event cards.
    let fill: RGB
    /// Text color on `fill`.
    let text: RGB
    /// Raised surface color for controls placed on `fill`.
    let raised: RGB
    /// Background fill for free (transparent) events.
    let pale: RGB
    let onPale: RGB
    /// Background fill for past events.
    let past: RGB
    let onPast: RGB
    /// Interior fill for outlined events awaiting an RSVP.
    let open: RGB
    let onOpen: RGB
    /// Accent color for dots, borders, and marks.
    let mark: RGB

    init(hex: String, dark: Bool, increasedContrast: Bool) {
        let window = dark ? RGB(hex: "#17191A") : .white
        let ink = RGB(hex: dark ? "#F1F2EF" : "#1B1D1C")
        let fill = CalendarTone.tone(of: hex)
        self.fill = fill
        text = increasedContrast ? .black : RGB(hex: "#17191A")
        raised = fill.mixed(with: .white, 0.45)
        pale = window.mixed(with: fill, increasedContrast ? 0.28 : 0.34)
        onPale = ink
        past = window.mixed(with: fill, 0.32)
        onPast =
            (dark ? ink.mixed(with: fill, 0.22) : RGB(hex: "#666B68"))
            .moved(toward: dark ? .white : .black, untilContrast: increasedContrast ? 7 : 4.6, on: past)
        open = dark ? RGB(hex: "#282B2D") : .white
        onOpen = ink
        mark = increasedContrast
            ? fill.moved(toward: dark ? .white : .black, untilContrast: 3, on: window) : fill
    }
}

extension EventPalette {
    init(hex: String, _ scheme: ColorScheme, _ contrast: ColorSchemeContrast) {
        self.init(hex: hex, dark: scheme == .dark, increasedContrast: contrast == .increased)
    }
}
