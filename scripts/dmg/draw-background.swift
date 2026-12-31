#!/usr/bin/env swift
// Draws the picture behind the icons in the disk image's window: Daze's mark and name, what it is,
// a headline, an arrow from the app to Applications drawn like a calendar's current time line, and a
// pill behind each icon's name, over a rising sun.
//
//   swift scripts/dmg/draw-background.swift
//
// Writes background.png and background@2x.png beside this script, in the app's fonts and the colors
// of its icon. `appIcon` and `applicationsIcon` here must match `icon_locations` in settings.py.
//
// Finder draws the picture from the top left of the window's content and never scales it. It draws
// the icons' names in black or white to suit the system's appearance, so the pills are a color that
// both read on.

import AppKit
import CoreText

// MARK: - Layout, in points from the top left

/// Taller than the window's content, so a shorter title bar shows more picture and not white.
let canvas = CGSize(width: 660, height: 420)
let margin: CGFloat = 44
let appIcon = CGPoint(x: 180, y: 240)
let applicationsIcon = CGPoint(x: 480, y: 240)
/// How far below an icon's center Finder centers its name, at 13 points.
let nameOffset: CGFloat = 84

// MARK: - Colors

func color(_ hex: UInt32, _ alpha: CGFloat = 1) -> NSColor {
    NSColor(
        srgbRed: CGFloat(hex >> 16 & 0xFF) / 255, green: CGFloat(hex >> 8 & 0xFF) / 255,
        blue: CGFloat(hex & 0xFF) / 255, alpha: alpha)
}

let ink = color(0x2B1712)
let quietInk = color(0x80574A)
let skyTop = color(0xFFF6EA)
let skyBottom = color(0xFFDFC2)
// The icon's layers, from the sun down.
let sun = color(0xEE4F2E)
let morning = color(0xF47A4C)
let afternoon = color(0xF79C6C)
let late = color(0xF6AE80)

// MARK: - Fonts

let here = URL(fileURLWithPath: #filePath).standardizedFileURL.deletingLastPathComponent()
for file in ["Gabarito.ttf", "Figtree.ttf"] {
    let url = here.appending(path: "../../apple/Daze/Fonts/\(file)").standardizedFileURL
    guard CTFontManagerRegisterFontsForURL(url as CFURL, .process, nil) else { fatalError("Couldn't register \(file)") }
}

func font(_ family: String, size: CGFloat, weight: CGFloat) -> NSFont {
    let weightAxis = 0x7767_6874  // 'wght'
    let descriptor = CTFontDescriptorCreateWithAttributes([
        kCTFontFamilyNameAttribute: family, kCTFontVariationAttribute: [weightAxis: weight],
    ] as CFDictionary)
    return CTFontCreateWithFontDescriptor(descriptor, size, nil) as NSFont
}

/// Draws a line with its ink's left edge at `x`, and returns the ink's width.
@discardableResult
func draw(_ text: String, _ font: NSFont, _ color: NSColor, tracking: CGFloat = 0, x: CGFloat, baseline: CGFloat) -> CGFloat {
    let line = CTLineCreateWithAttributedString(NSAttributedString(
        string: text, attributes: [.font: font, .foregroundColor: color, .kern: tracking * font.pointSize]))
    let bounds = CTLineGetBoundsWithOptions(line, .useGlyphPathBounds)
    let context = NSGraphicsContext.current!.cgContext
    // The context is flipped; text is drawn upright from its baseline.
    context.textMatrix = CGAffineTransform(scaleX: 1, y: -1)
    context.textPosition = CGPoint(x: x - bounds.minX, y: baseline)
    CTLineDraw(line, context)
    return bounds.width
}

// MARK: - The pieces

func fill(_ color: NSColor, _ rect: CGRect, radius: CGFloat) {
    color.setFill()
    NSBezierPath(roundedRect: rect, xRadius: radius, yRadius: radius).fill()
}

/// The icon's drawing, a sun over three events, `height` tall.
func drawMark(origin: CGPoint, height: CGFloat) {
    // The drawing's bounds in the icon's 1024 points.
    let bounds = CGRect(x: 152, y: 168, width: 720, height: 696)
    let context = NSGraphicsContext.current!.cgContext
    context.saveGState()
    context.translateBy(x: origin.x, y: origin.y)
    context.scaleBy(x: height / bounds.height, y: height / bounds.height)
    context.translateBy(x: -bounds.minX, y: -bounds.minY)
    context.setFillColor(sun.cgColor)
    context.move(to: CGPoint(x: 224, y: 480))
    context.addArc(center: CGPoint(x: 512, y: 456), radius: 288, startAngle: .pi, endAngle: 0, clockwise: false)
    context.addLine(to: CGPoint(x: 800, y: 480))
    context.fillPath()
    fill(morning, CGRect(x: 152, y: 512, width: 560, height: 96), radius: 48)
    fill(afternoon, CGRect(x: 352, y: 640, width: 520, height: 96), radius: 48)
    fill(late, CGRect(x: 232, y: 768, width: 368, height: 96), radius: 48)
    context.restoreGState()
}

/// The sky, and a sun rising from the bottom edge in widening rings.
func drawSky() {
    let sky = CGRect(origin: .zero, size: canvas)
    NSGradient(starting: skyTop, ending: skyBottom)!.draw(in: sky, angle: 90)
    for (radius, alpha) in [(410.0, 0.10), (300.0, 0.13), (190.0, 0.17)] {
        let center = CGPoint(x: canvas.width / 2, y: canvas.height + 40)
        color(0xF79C6C, alpha).setFill()
        NSBezierPath(ovalIn: CGRect(x: center.x - radius, y: center.y - radius, width: radius * 2, height: radius * 2)).fill()
    }
}

/// A calendar's current time line, with an arrowhead.
func drawArrow(from start: CGFloat, to end: CGFloat, y: CGFloat) {
    let head: CGFloat = 12
    let path = NSBezierPath()
    path.lineWidth = 5
    path.lineCapStyle = .round
    path.lineJoinStyle = .round
    path.move(to: CGPoint(x: start, y: y))
    path.line(to: CGPoint(x: end, y: y))
    path.move(to: CGPoint(x: end - head, y: y - head))
    path.line(to: CGPoint(x: end, y: y))
    path.line(to: CGPoint(x: end - head, y: y + head))
    sun.setStroke()
    path.stroke()
    fill(sun, CGRect(x: start - 8, y: y - 8, width: 16, height: 16), radius: 8)
}

func drawPill(under icon: CGPoint) {
    fill(morning, CGRect(x: icon.x - 59, y: icon.y + nameOffset - 13, width: 118, height: 26), radius: 13)
}

func drawBackground() {
    drawSky()
    drawMark(origin: CGPoint(x: margin, y: 33), height: 26)
    let nameWidth = draw("Daze", font("Gabarito", size: 21, weight: 700), ink, x: margin + 35, baseline: 53)
    draw("A calendar for the Mac", font("Figtree", size: 14, weight: 600), quietInk, x: margin + 35 + nameWidth + 12, baseline: 53)

    // Sized to run from margin to margin.
    let headline = "Make a day of it."
    let measure = CTLineCreateWithAttributedString(NSAttributedString(
        string: headline, attributes: [.font: font("Gabarito", size: 100, weight: 700), .kern: -2.5]))
    let width = CTLineGetBoundsWithOptions(measure, .useGlyphPathBounds).width
    let size = 100 * (canvas.width - margin * 2) / width
    draw(headline, font("Gabarito", size: size, weight: 700), ink, tracking: -0.025, x: margin, baseline: 134)

    drawArrow(from: appIcon.x + 88, to: applicationsIcon.x - 86, y: appIcon.y)
    drawPill(under: appIcon)
    drawPill(under: applicationsIcon)
}

// MARK: - Writing

for scale in [1, 2] {
    let rep = NSBitmapImageRep(
        bitmapDataPlanes: nil, pixelsWide: Int(canvas.width) * scale, pixelsHigh: Int(canvas.height) * scale,
        bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
        bytesPerRow: 0, bitsPerPixel: 0)!
    rep.size = canvas
    let context = NSGraphicsContext(bitmapImageRep: rep)!.cgContext
    // Top-left origin, as Finder lays the window out.
    context.translateBy(x: 0, y: canvas.height)
    context.scaleBy(x: 1, y: -1)
    NSGraphicsContext.current = NSGraphicsContext(cgContext: context, flipped: true)
    drawBackground()
    NSGraphicsContext.current = nil

    let name = scale == 1 ? "background.png" : "background@\(scale)x.png"
    let png = (rep.retagging(with: .sRGB) ?? rep).representation(using: .png, properties: [:])!
    try png.write(to: here.appending(path: name))
    print("Wrote scripts/dmg/\(name)")
}
