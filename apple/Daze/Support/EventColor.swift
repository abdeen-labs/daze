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

    /// Parses the engine's `#RRGGBB`. Anything else becomes gray.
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

    /// Mixes in `amount` (0 to 1) of another color.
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

/// Resolved colors for rendering an event. Offered palette colors use tuned values in
/// `CalendarSwatch`; other colors are derived here to preserve readability in light mode,
/// dark mode, and Increase Contrast.
nonisolated struct EventPalette: Equatable, Sendable {
    /// Background fill behind an event's title.
    let fill: RGB
    /// Stripe color drawn over `fill` for tentative events.
    let stripe: RGB
    /// Title text color on `fill`.
    let text: RGB
    /// Secondary text color (time and location) on `fill`.
    let detail: RGB
    /// Bars, dots, borders, and other marks on the window background.
    let mark: RGB
    /// Checkmark color on `mark`.
    let onMark: RGB
    /// Background fill for a selected event.
    let selectedFill: RGB
    /// Text color on `selectedFill`.
    let selectedText: RGB

    init(hex: String, dark: Bool, increasedContrast: Bool) {
        let window = dark ? RGB(red: 0.12, green: 0.12, blue: 0.13) : .white
        let ink: RGB = dark ? .white : .black
        let base = RGB(hex: hex)
        let swatch = CalendarSwatch.named(hex)
        let tones = dark ? swatch?.dark : swatch?.light

        let fill =
            tones?.fill
            // Darken bright colors in dark mode enough to maintain text contrast.
            ?? base.mixed(with: window, dark ? 0.72 : 0.84)
            .moved(toward: window, untilContrast: 9.5, on: ink)
        let text = (tones?.text ?? base)
            .moved(toward: ink, untilContrast: increasedContrast ? 12 : 9, on: fill)
        self.fill = fill
        self.text = text
        stripe = fill.mixed(with: window, 0.5)
        detail = increasedContrast
            ? text
            : text.mixed(with: fill, 0.25).moved(toward: ink, untilContrast: 4.6, on: fill)
        mark = (tones?.bar ?? base)
            .moved(toward: ink, untilContrast: increasedContrast ? 4.5 : 3, on: window)
        // Marks are light in dark mode, so a dark checkmark suits all of them.
        onMark = !dark && mark.contrast(with: .white) >= 3 ? .white : .black
        // Darken light colors so white selected text maintains contrast.
        selectedFill = (swatch?.light.bar ?? base)
            .moved(toward: .black, untilContrast: increasedContrast ? 8 : 4.8, on: .white)
        selectedText = .white
    }
}

extension EventPalette {
    init(hex: String, _ scheme: ColorScheme, _ contrast: ColorSchemeContrast) {
        self.init(hex: hex, dark: scheme == .dark, increasedContrast: contrast == .increased)
    }
}
