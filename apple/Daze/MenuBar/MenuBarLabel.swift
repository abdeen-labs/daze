#if os(macOS)
    import DazeFFI
    import SwiftUI

    /// Visual content and VoiceOver description for the menu bar item.
    nonisolated struct MenuBarLabel: Equatable, Sendable {
        let showsIcon: Bool
        /// "30" or "Wed 30".
        let day: String?
        let showsCall: Bool
        /// "Roadmap review in 12 min".
        let event: String?
        let spoken: String

        init(
            options: MenuBarOptions, occurrences: [OccurrenceView], hasCall: Bool, nowMs: Int64,
            today: Day, context: DateContext
        ) {
            let locale = context.calendar.locale ?? .current
            let number = context.format(today, context.style.day())
            showsIcon = options.look.showsIcon
            day =
                switch options.look {
                case .icon: nil
                case .iconAndDay, .day: number
                case .date:
                    String(
                        localized:
                            "\(context.format(today, context.style.weekday(.abbreviated))) \(number)",
                        comment: "Menu bar date format: abbreviated weekday and day number, e.g. Wed 30")
                }
            showsCall = hasCall && options.showsCallIcon

            var spoken = ["Daze"]
            if day != nil {
                spoken.append(
                    context.format(today, context.style.weekday(.wide).month(.wide).day()))
            }
            let next =
                options.showsNextEvent
                ? MenuBarNextEvent.event(
                    in: occurrences, nowMs: nowMs, lead: options.lead, context: context) : nil
            event = next.map {
                MenuBarNextEvent.text(for: $0, nowMs: nowMs, options: options, locale: locale)
            }
            if let next {
                let time = MenuBarNextEvent.timeLeft(
                    startMs: next.startMs, nowMs: nowMs, width: .wide, locale: locale)
                spoken.append(options.hidesTitles ? time : "\(next.displayTitle) \(time)")
            }
            if showsCall {
                spoken.append(
                    String(
                        localized: "Call ready to join",
                        comment: "Read by VoiceOver for the menu bar item."))
            }
            self.spoken = spoken.joined(separator: ", ")
        }
    }

    extension MenuBarLabel {
        private enum Piece {
            case icon(DazeIcon)
            case text(String)
        }

        /// Renders the menu bar item as a single template image. `MenuBarExtra` displays only the
        /// first image and text in its label and ignores label accessibility modifiers, but
        /// preserves `NSImage.accessibilityDescription`.
        func image(isRightToLeft: Bool = NSApp.userInterfaceLayoutDirection == .rightToLeft)
            -> NSImage
        {
            var pieces: [(gap: CGFloat, piece: Piece)] = []
            if showsIcon { pieces.append((0, .icon(.calendar))) }
            if let day { pieces.append((3, .text(day))) }
            if showsCall { pieces.append((7, .icon(.video))) }
            if let event {
                if day != nil, !showsCall { pieces.append((5, .text("·"))) }
                pieces.append((5, .text(event)))
            }
            // Tabular digits prevent neighboring menu bar items from shifting as the countdown updates.
            let font = NSFont.monospacedDigitSystemFont(
                ofSize: NSFont.menuBarFont(ofSize: 0).pointSize, weight: .regular)
            let attributes: [NSAttributedString.Key: Any] = [
                .font: font, .foregroundColor: NSColor.black,
            ]

            var x: CGFloat = 0
            var placed: [(x: CGFloat, width: CGFloat, piece: Piece)] = []
            for (gap, piece) in pieces {
                if !placed.isEmpty { x += gap }
                let width: CGFloat =
                    switch piece {
                    case .icon: Self.iconSize
                    case .text(let text):
                        (text as NSString).size(withAttributes: attributes).width.rounded(.up)
                    }
                placed.append((x, width, piece))
                x += width
            }
            let total = x
            let image = NSImage(size: NSSize(width: total, height: Self.height), flipped: false) {
                _ in
                for (x, width, piece) in placed {
                    let x = isRightToLeft ? total - x - width : x
                    switch piece {
                    case .icon(let icon):
                        NSImage(named: "Icons/\(icon.rawValue)")?.draw(
                            in: NSRect(
                                x: x, y: (Self.height - Self.iconSize) / 2, width: Self.iconSize,
                                height: Self.iconSize))
                    case .text(let text):
                        // Vertically aligns cap height with the icons.
                        let y = (Self.height - font.capHeight) / 2 + font.descender
                        (text as NSString).draw(at: NSPoint(x: x, y: y), withAttributes: attributes)
                    }
                }
                return true
            }
            image.isTemplate = true
            image.accessibilityDescription = spoken
            return image
        }

        private static let iconSize: CGFloat = 17
        private static let height: CGFloat = 18
    }
#endif
