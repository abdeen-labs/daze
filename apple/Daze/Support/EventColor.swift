import SwiftUI

/// An sRGB color as plain numbers, for the contrast math behind event chips.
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

    /// This color moved toward `target` only as far as it takes to reach `ratio` against
    /// `background`.
    func moved(toward target: RGB, untilContrast ratio: Double, on background: RGB) -> RGB {
        for step in 0...20 {
            let candidate = mixed(with: target, Double(step) / 20)
            if candidate.contrast(with: background) >= ratio { return candidate }
        }
        return target
    }
}

/// The colors an event is drawn in. Calendar colors the app offers use the tuned values in
/// `CalendarSwatch`; any other color is derived here, so that text stays readable in light
/// and dark mode and with Increase Contrast on.
nonisolated struct EventPalette: Equatable, Sendable {
    /// Behind an event's title.
    let fill: RGB
    /// Drawn over `fill` for tentative events. It is closer to the window's background than
    /// `fill` is, so `text` stands out from it at least as well.
    let stripe: RGB
    /// The title on `fill`.
    let text: RGB
    /// The time and place on `fill`, quieter than `text`.
    let detail: RGB
    /// Bars, dots, borders and other marks on the window's own background.
    let mark: RGB
    /// A checkmark on `mark`.
    let onMark: RGB
    /// Behind the title of a selected event.
    let selectedFill: RGB
    /// Text on `selectedFill`.
    let selectedText: RGB

    init(hex: String, dark: Bool, increasedContrast: Bool) {
        let window = dark ? RGB(red: 0.12, green: 0.12, blue: 0.13) : .white
        let ink: RGB = dark ? .white : .black
        let base = RGB(hex: hex)
        let swatch = CalendarSwatch.named(hex)
        let tones = dark ? swatch?.dark : swatch?.light

        let fill =
            tones?.fill
            // A bright color in dark mode has to go darker than most before any text can
            // stand out from it.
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
        // White text on every selected chip, as the system does, so darken a light color.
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
