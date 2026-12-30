import Foundation

/// Maps raw calendar colors to normalized pastel tones light enough for near-black text and
/// visually balanced in saturation.
nonisolated enum CalendarTone {
    /// Returns the curated tone for palette colors, or derives an OKLCH-matched tone preserving
    /// hue for external colors (such as Google calendars).
    static func tone(of hex: String) -> RGB {
        chosen[hex.uppercased()].map { RGB(hex: $0) } ?? derived(from: RGB(hex: hex))
    }

    static func isChosen(_ hex: String) -> Bool { chosen[hex.uppercased()] != nil }

    private static let chosen: [String: String] = [
        "#1A73E8": "#8CB8FF",  // Blue
        "#33B679": "#79D29C",  // Green
        "#F4511E": "#FFB56D",  // Orange
        "#8E24AA": "#C7AFFF",  // Purple
        "#D50000": "#FF9D8C",  // Red
        "#F6BF26": "#FFD257",  // Yellow
        "#00897B": "#6BD3CA",  // Teal
        "#D81B60": "#FFA6CB",  // Pink
        "#3F51B5": "#A6B0FF",  // Indigo
        "#795548": "#D8B391",  // Brown
        "#616161": "#C3C8CB",  // Gray
    ]

    /// Derives a normalized tone in OKLCH so lightness is perceptually uniform across hues.
    private static func derived(from color: RGB) -> RGB {
        let (_, chroma, hue) = OKLCH.from(color)
        // Yellows appear muddy unless lifted to a higher lightness.
        let yellow = max(0, 1 - abs(hue - 1.6) / 0.6)
        let lightness = 0.79 + 0.08 * yellow
        // Preserve low-chroma grays; clamp chromatic colors to match the curated palette's chroma range.
        var target = chroma < 0.03 ? chroma : min(max(chroma, 0.09), 0.13 + 0.03 * yellow)
        while target > 0, !OKLCH.fits(lightness, target, hue) { target -= 0.005 }
        return OKLCH.color(lightness, max(target, 0), hue)
    }
}

/// Björn Ottosson's OKLab, in polar form. Hue is in radians.
nonisolated private enum OKLCH {
    static func from(_ color: RGB) -> (lightness: Double, chroma: Double, hue: Double) {
        func linear(_ value: Double) -> Double {
            value <= 0.04045 ? value / 12.92 : pow((value + 0.055) / 1.055, 2.4)
        }
        let (r, g, b) = (linear(color.red), linear(color.green), linear(color.blue))
        let l = cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b)
        let m = cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b)
        let s = cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b)
        let x = 1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s
        let y = 0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s
        return (
            0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s, hypot(x, y), atan2(y, x)
        )
    }

    private static func linear(_ lightness: Double, _ chroma: Double, _ hue: Double) -> [Double] {
        let (x, y) = (chroma * cos(hue), chroma * sin(hue))
        let l = pow(lightness + 0.3963377774 * x + 0.2158037573 * y, 3)
        let m = pow(lightness - 0.1055613458 * x - 0.0638541728 * y, 3)
        let s = pow(lightness - 0.0894841775 * x - 1.2914855480 * y, 3)
        return [
            4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
            -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
            -0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s,
        ]
    }

    static func fits(_ lightness: Double, _ chroma: Double, _ hue: Double) -> Bool {
        linear(lightness, chroma, hue).allSatisfy { (0...1).contains($0) }
    }

    static func color(_ lightness: Double, _ chroma: Double, _ hue: Double) -> RGB {
        let parts = linear(lightness, chroma, hue).map { value in
            let value = min(max(value, 0), 1)
            return value <= 0.0031308 ? 12.92 * value : 1.055 * pow(value, 1 / 2.4) - 0.055
        }
        return RGB(red: parts[0], green: parts[1], blue: parts[2])
    }
}
