#!/usr/bin/env swift
// Generates the Finder window background images for the macOS release DMG:
// Daze mark and title, drag instruction, directional arrow, and label backing pills.
//
//   swift scripts/dmg/draw-background.swift
//
// Outputs background.png (1x) and background@2x.png (2x) next to this script using the
// app's bundled fonts and icon palette. `appIcon` and `applicationsIcon` must match
// `icon_locations` in settings.py.
//
// Finder anchors the background at the window's top-left content origin without scaling.
// Icon labels render in black or white depending on system appearance, so the backing
// pills use a mid-tone color legible with both.

import AppKit
import CoreText

// MARK: - Layout (points, top-left origin)

/// Slightly taller than the window content rect to prevent white gaps under shorter title bars.
let canvas = CGSize(width: 660, height: 420)
let appIcon = CGPoint(x: 180, y: 240)
let applicationsIcon = CGPoint(x: 480, y: 240)
/// Vertical offset from icon center to Finder's 13pt label center.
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
// Icon palette layers, top to bottom.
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

func makeLine(_ text: String, _ font: NSFont, _ color: NSColor, tracking: CGFloat = 0) -> (CTLine, CGRect) {
    let line = CTLineCreateWithAttributedString(NSAttributedString(
        string: text, attributes: [.font: font, .foregroundColor: color, .kern: tracking * font.pointSize]))
    return (line, CTLineGetBoundsWithOptions(line, .useGlyphPathBounds))
}

/// Draws a text line with its glyph ink left edge at `x` and returns the ink width.
@discardableResult
func draw(_ text: String, _ font: NSFont, _ color: NSColor, tracking: CGFloat = 0, x: CGFloat, baseline: CGFloat) -> CGFloat {
    let (line, bounds) = makeLine(text, font, color, tracking: tracking)
    let context = NSGraphicsContext.current!.cgContext
    // Context is flipped; restore upright text orientation along the baseline.
    context.textMatrix = CGAffineTransform(scaleX: 1, y: -1)
    context.textPosition = CGPoint(x: x - bounds.minX, y: baseline)
    CTLineDraw(line, context)
    return bounds.width
}

// MARK: - Drawing

func fill(_ color: NSColor, _ rect: CGRect, radius: CGFloat) {
    color.setFill()
    NSBezierPath(roundedRect: rect, xRadius: radius, yRadius: radius).fill()
}

/// Renders the app icon mark (sun and three bars) scaled to `height` and returns its rendered width.
@discardableResult
func drawMark(origin: CGPoint, height: CGFloat) -> CGFloat {
    // Mark bounds in the 1024pt icon coordinate space.
    let bounds = CGRect(x: 152, y: 168, width: 720, height: 696)
    let scale = height / bounds.height
    let context = NSGraphicsContext.current!.cgContext
    context.saveGState()
    context.translateBy(x: origin.x, y: origin.y)
    context.scaleBy(x: scale, y: scale)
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
    return bounds.width * scale
}

/// Renders the background gradient and concentric bottom rings.
func drawSky() {
    let sky = CGRect(origin: .zero, size: canvas)
    NSGradient(starting: skyTop, ending: skyBottom)!.draw(in: sky, angle: 90)
    for (radius, alpha) in [(410.0, 0.10), (300.0, 0.13), (190.0, 0.17)] {
        let center = CGPoint(x: canvas.width / 2, y: canvas.height + 40)
        color(0xF79C6C, alpha).setFill()
        NSBezierPath(ovalIn: CGRect(x: center.x - radius, y: center.y - radius, width: radius * 2, height: radius * 2)).fill()
    }
}

/// Renders a horizontal arrow from `start` to `end` at `y`.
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

    let markHeight: CGFloat = 30
    let markWidth = markHeight * (720.0 / 696.0)
    let markGap: CGFloat = 10
    let titleFont = font("Gabarito", size: 24, weight: 700)
    let titleWidth = makeLine("Daze", titleFont, ink).1.width
    let pairWidth = markWidth + markGap + titleWidth
    let pairX = (canvas.width - pairWidth) / 2
    drawMark(origin: CGPoint(x: pairX, y: 44), height: markHeight)
    draw("Daze", titleFont, ink, x: pairX + markWidth + markGap, baseline: 68)

    let instruction = "Drag Daze to Applications"
    let instructionFont = font("Figtree", size: 15, weight: 600)
    let instructionWidth = makeLine(instruction, instructionFont, quietInk).1.width
    draw(instruction, instructionFont, quietInk, x: (canvas.width - instructionWidth) / 2, baseline: 108)

    drawArrow(from: appIcon.x + 88, to: applicationsIcon.x - 86, y: appIcon.y)
    drawPill(under: appIcon)
    drawPill(under: applicationsIcon)
}

// MARK: - Output

for scale in [1, 2] {
    let rep = NSBitmapImageRep(
        bitmapDataPlanes: nil, pixelsWide: Int(canvas.width) * scale, pixelsHigh: Int(canvas.height) * scale,
        bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
        bytesPerRow: 0, bitsPerPixel: 0)!
    rep.size = canvas
    let context = NSGraphicsContext(bitmapImageRep: rep)!.cgContext
    // Flip to top-left origin to match Finder's coordinate system.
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
