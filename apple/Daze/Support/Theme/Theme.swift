import SwiftUI

/// The measurements, type and line strengths the calendar views share. Colors are in
/// `ThemeColors.swift` and, for calendars, `CalendarSwatch` and `EventPalette`.
nonisolated enum Theme {
    enum Space {
        static let hairline: CGFloat = 1
        static let xxs: CGFloat = 2
        static let xs: CGFloat = 4
        static let s: CGFloat = 6
        static let m: CGFloat = 8
        static let l: CGFloat = 12
        static let xl: CGFloat = 16
        static let xxl: CGFloat = 24
    }

    enum Radius {
        /// Month rows and all-day bars.
        static let chip: CGFloat = 5
        /// Blocks in the time grid, and the wash behind a selected day.
        static let block: CGFloat = 6
        /// Buttons, menus and fields.
        static let control: CGFloat = 7
    }

    enum Motion {
        static let hover = Animation.easeOut(duration: 0.12)
        static let slide = Animation.snappy(duration: 0.22)
    }

    /// The switch, a rounded rectangle like the calendar swatches.
    enum Switch {
        static let size = CGSize(width: 36, height: 20)
        static let knob: CGFloat = 14
        static let inset: CGFloat = 3
        static let radius: CGFloat = 7
        static let knobRadius: CGFloat = 4.5
    }

    /// An event as drawn in any view.
    enum Event {
        /// The full-strength bar at the leading edge.
        static let barWidth: CGFloat = 3
        /// Between that bar and the top and bottom of a block.
        static let barInset: CGFloat = 3
        /// The mark in front of a timed event in the month.
        static let dot: CGFloat = 7
        static let outline: CGFloat = 1
        static let stripe: CGFloat = 3
        static let stripeSpacing: CGFloat = 8
        static let hollowDotLine: CGFloat = 1.5
        /// The height of one line of `Type.event`.
        #if os(macOS)
            static let textLine: CGFloat = 14
        #else
            static let textLine: CGFloat = 16
        #endif
        /// How far a block sits inside the frame the layout gives it, to part it from its
        /// neighbors and the column lines.
        static let blockInset: CGFloat = 1
        /// Below this a title is cut off at the edge, because an ellipsis would take most of
        /// the room.
        static let legibleWidth: CGFloat = 44
        /// While its copy is being dragged.
        static let draggedOpacity = 0.35
    }

    enum Toolbar {
        /// What the buttons beside the period's title take.
        static let controlsWidth: CGFloat = 384
        /// What the words "New Event" add to that.
        static let newEventWords: CGFloat = 82
        /// The narrowest calendar that has room for them.
        static let wordsWidth: CGFloat = 820
        static let titleWidth: ClosedRange<CGFloat> = 80...400
    }

    enum Month {
        static let headerHeight: CGFloat = 28
        static let line: CGFloat = 18
        static let lineSpacing: CGFloat = 2
        static let numberSize: CGFloat = 22
        /// Events on days that belong to the months before and after.
        static let outsideOpacity = 0.55
    }

    enum Grid {
        /// The height of an hour, unless a tall window has room for more.
        static let hourHeight: CGFloat = 52
        static let labelWidth: CGFloat = 54
        static let headerHeight: CGFloat = 36
        static let numberSize: CGFloat = 24
        static let nowLine: CGFloat = 1.5
        static let nowDot: CGFloat = 7
    }

    enum Detail {
        static let width: CGFloat = 320
        static let maxHeight: CGFloat = 460
        /// The column of symbols, which the title's color bar shares.
        #if os(macOS)
            static let iconColumn: CGFloat = 18
        #else
            static let iconColumn: CGFloat = 24
        #endif
        static let titleBar: CGFloat = 4
        static let rowSpacing: CGFloat = 10
        static let swatch: CGFloat = 10
    }

    /// The popover behind "+N more".
    enum DayList {
        static let width: CGFloat = 280
        static let maxHeight: CGFloat = 360
    }

    enum Editor {
        static let width: CGFloat = 480
        static let fieldsHeight: ClosedRange<CGFloat> = 300...640
        static let margin: CGFloat = 20
        static let titleBar: CGFloat = 5
        static let titleHeight: CGFloat = 30
        static let iconColumn: CGFloat = 20
        static let labelColumn: CGFloat = 108
        static let rowHeight: CGFloat = 28
        /// One of the seven days a weekly rule can fall on.
        static let dayWidth: CGFloat = 36
        static let rowSpacing: CGFloat = 4
    }

    enum Typeface {
        static let period = Font.title2.weight(.semibold)
        static let periodYear = Font.title2
        /// Titles and times on events.
        #if os(macOS)
            static let event = Font.subheadline
        #else
            static let event = Font.caption
        #endif
        static let hour = Font.caption.monospacedDigit()
        static let weekday = Font.callout.weight(.medium)
        static let monthDay = Font.body.monospacedDigit()
        static let gridDay = Font.title3.weight(.semibold).monospacedDigit()
        static let detailTitle = Font.title3.weight(.semibold)
        static let editorTitle = Font.title.weight(.semibold)
        static let note = Font.callout
    }
}
