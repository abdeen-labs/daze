import SwiftUI

/// Measurements and type. Colors are in `ThemeColors.swift`, `CalendarTone`, and `EventPalette`.
nonisolated enum Theme {
    enum Space {
        static let xxs: CGFloat = 2
        static let xs: CGFloat = 4
        static let s: CGFloat = 6
        static let m: CGFloat = 8
        static let l: CGFloat = 12
        static let xl: CGFloat = 16
        static let xxl: CGFloat = 24
    }

    enum Radius {
        /// Events in the time grid.
        #if os(macOS)
            static let block: CGFloat = 10
        #else
            static let block: CGFloat = 13
        #endif
        /// Text fields and the time ribbon's track.
        static let field: CGFloat = 12
        /// Day columns and month cells.
        #if os(macOS)
            static let lane: CGFloat = 16
        #else
            static let lane: CGFloat = 14
        #endif
        /// The top of a day in the time grid.
        #if os(macOS)
            static let laneTop: CGFloat = 16
        #else
            static let laneTop: CGFloat = 22
        #endif
        /// Menus and small panels.
        static let menu: CGFloat = 16
        static let menuRow: CGFloat = 11
        static let panel: CGFloat = 18
        /// Cards that float over the calendar.
        static let card: CGFloat = 22
        static let window: CGFloat = 26
    }

    enum Motion {
        static let hover = Animation.easeOut(duration: 0.12)
        static let slide = Animation.snappy(duration: 0.24)
        static let appear = Animation.snappy(duration: 0.2, extraBounce: 0.06)
    }

    enum Control {
        #if os(macOS)
            static let height: CGFloat = 34
            static let smallHeight: CGFloat = 28
            static let fieldHeight: CGFloat = 36
            static let menuRow: CGFloat = 32
            static let pill: CGFloat = 30
        #else
            static let height: CGFloat = 44
            static let smallHeight: CGFloat = 38
            static let fieldHeight: CGFloat = 46
            static let menuRow: CGFloat = 46
            static let pill: CGFloat = 40
        #endif
        /// Space between pills that belong together.
        static let pillSpacing: CGFloat = 6
    }

    enum Switch {
        static let size = CGSize(width: 42, height: 24)
        static let knob: CGFloat = 16
        static let restingKnob: CGFloat = 12
        static let line: CGFloat = 2
    }

    /// An event as drawn in any view.
    enum Event {
        static let outline: CGFloat = 2
        #if os(macOS)
            static let dot: CGFloat = 10
        #else
            static let dot: CGFloat = 12
        #endif
        /// One line of `Typeface.event`.
        #if os(macOS)
            static let textLine: CGFloat = 15
            static let inset = CGSize(width: 9, height: 6)
        #else
            static let textLine: CGFloat = 18
            static let inset = CGSize(width: 11, height: 7)
        #endif
        /// Below this width, titles are cut off at the edge instead of getting an ellipsis.
        static let legibleWidth: CGFloat = 44
        /// Opacity of the source event while dragging.
        static let draggedOpacity = 0.35
    }

    enum Agenda {
        static let width: CGFloat = 300
        static let margin: CGFloat = 12
        static let timeColumn: CGFloat = 46
        #if os(macOS)
            static let row: CGFloat = 33
        #else
            static let row: CGFloat = 44
        #endif
        /// Keeps the window's own buttons clear of the date.
        static let topSpace: CGFloat = 56
    }

    enum Toolbar {
        static let height: CGFloat = 64
        /// Minimum calendar width to show the words on the button for a new event.
        static let wordsWidth: CGFloat = 780
        /// Minimum calendar width to show every view's name instead of a menu of them.
        static let switcherWidth: CGFloat = 720
    }

    enum Month {
        static let headerHeight: CGFloat = 32
        static let line: CGFloat = 21
        static let lineSpacing: CGFloat = 3
        static let gap: CGFloat = 6
        /// Opacity for events on days outside the current month.
        static let outsideOpacity = 0.5
    }

    enum Grid {
        /// Default hour row height (expands if the window is taller).
        #if os(macOS)
            static let hourHeight: CGFloat = 53
            static let labelWidth: CGFloat = 55
            /// Space between the hours and the days.
            static let labelGap: CGFloat = 12
            static let headerHeight: CGFloat = 38
        #else
            static let hourHeight: CGFloat = 65
            static let labelWidth: CGFloat = 47
            static let labelGap: CGFloat = 6
            static let headerHeight: CGFloat = 32
        #endif
        /// Space between day columns.
        static let gap: CGFloat = 6
        /// How much wider today is than the other days of a week.
        static let todayWidth: CGFloat = 1.9
        #if os(macOS)
            static let bar: CGFloat = 24
            static let barSpacing: CGFloat = 4
        #else
            static let bar: CGFloat = 30
            static let barSpacing: CGFloat = 5
        #endif
        static let nowLine: CGFloat = 3
    }

    enum Card {
        static let width: CGFloat = 326
        static let padding: CGFloat = 20
        static let maxHeight: CGFloat = 520
        /// Space between a card and the event it belongs to.
        static let gap: CGFloat = 10
        /// Space between a card and the window's edges.
        static let margin: CGFloat = 12
        static let icon: CGFloat = 16
    }

    enum Editor {
        static let width: CGFloat = 416
        static let largeSize = CGSize(width: 860, height: 660)
        static let scheduleWidth: CGFloat = 300
        static let padding: CGFloat = 22
        static let largePadding: CGFloat = 28
        static let sectionSpacing: CGFloat = 15
        static let trackHeight: CGFloat = 52
        /// How near an end of the event on the ribbon a drag still takes hold of it.
        #if os(macOS)
            static let gripReach: CGFloat = 12
        #else
            static let gripReach: CGFloat = 22
        #endif
        /// The large editor's schedule.
        static let scheduleHour: CGFloat = 42
        /// More calendars than this are in a menu instead of pills.
        static let mostPills = 8
    }

    enum Phone {
        static let margin: CGFloat = 20
        /// How much of the next day shows beside a day.
        static let peek: CGFloat = 46
        static let dock: CGFloat = 60
        /// The window's color around the dock, which keeps it apart from what is under it.
        static let dockRing: CGFloat = 5
        /// The widest the dock gets, on a phone on its side.
        static let dockWidth: CGFloat = 400
        /// In the header of a short screen.
        static let shortDock: CGFloat = 40
        static let shortDockWidth: CGFloat = 280
        static let monthTile: CGFloat = 58
        static let monthGap: CGFloat = 4
    }

    /// Figtree for reading and Gabarito for headings. Both are open fonts that come with the app.
    enum Typeface {
        #if os(macOS)
            private static let step: CGFloat = 0
        #else
            private static let step: CGFloat = 3
        #endif

        static let body = text(13, .medium)
        static let strong = text(13, .semibold)
        static let note = text(12, .medium, relativeTo: .callout)
        /// Titles and times on events.
        #if os(macOS)
            static let event = text(12, .medium, relativeTo: .subheadline)
        #else
            static let event = text(11, .medium, relativeTo: .subheadline)
        #endif
        static let hour = text(11, .medium, relativeTo: .caption).monospacedDigit()
        static let weekday = text(13, .medium, relativeTo: .callout)

        static let windowTitle = heading(27, relativeTo: .title)
        static let agendaTitle = heading(31, relativeTo: .largeTitle)
        static let cardTitle = heading(26, relativeTo: .title)
        static let editorTitle = heading(27, relativeTo: .title)
        static let largeEditorTitle = heading(30, relativeTo: .largeTitle)
        static let phoneTitle = heading(31, relativeTo: .largeTitle)
        static let gridDay = heading(21, relativeTo: .title3)
        static let monthDay = heading(16, relativeTo: .headline)
        static let openTitle = heading(19, relativeTo: .title3)
        static let ribbon = heading(21, relativeTo: .title3)
        static let section = heading(16, relativeTo: .headline)
        static let page = heading(22, relativeTo: .title2)

        /// Codes and keys, where every character has to be told apart.
        static let code = Font.system(size: 13, design: .monospaced)
        static let largeCode = Font.system(size: 18, weight: .semibold, design: .monospaced)

        static func text(
            _ size: CGFloat, _ weight: Font.Weight, relativeTo style: Font.TextStyle = .body
        ) -> Font {
            .custom("Figtree", size: size + step, relativeTo: style).weight(weight)
        }

        static func heading(_ size: CGFloat, relativeTo style: Font.TextStyle) -> Font {
            .custom("Gabarito", size: size + step, relativeTo: style).weight(.semibold)
        }
    }
}

extension View {
    /// The soft shadow of a card that floats over the calendar. Cards have no outline, except when
    /// the user asks for more contrast.
    func floatingCard(cornerRadius: CGFloat = Theme.Radius.card) -> some View {
        modifier(FloatingCard(cornerRadius: cornerRadius))
    }
}

private struct FloatingCard: ViewModifier {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast

    let cornerRadius: CGFloat

    func body(content: Content) -> some View {
        let shape = RoundedRectangle(cornerRadius: cornerRadius)
        content
            .clipShape(shape)
            .overlay {
                if contrast == .increased { shape.strokeBorder(.dazeInk, lineWidth: 1.5) }
            }
            .background {
                let isDark = colorScheme == .dark
                shape
                    .fill(.black.opacity(isDark ? 0.55 : 0.22))
                    .padding(isDark ? 0 : 5)
                    .offset(y: 13)
                    .blur(radius: 20)
                shape.fill(.black.opacity(isDark ? 0.3 : 0.1)).offset(y: 2).blur(radius: 4)
            }
    }
}

/// Daze's round-ended shape. Its ends are true half circles, unlike the system capsule's.
nonisolated struct Pill: InsettableShape {
    var inset: CGFloat = 0

    func path(in rect: CGRect) -> Path {
        let rect = rect.insetBy(dx: inset, dy: inset)
        let radius = max(0, min(rect.width, rect.height) / 2)
        return Path(roundedRect: rect, cornerRadius: radius, style: .circular)
    }

    func inset(by amount: CGFloat) -> Pill { Pill(inset: inset + amount) }
}
