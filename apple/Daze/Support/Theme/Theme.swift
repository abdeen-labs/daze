import SwiftUI

/// Shared layout measurements, typography, and line weights. Colors live in `ThemeColors.swift`,
/// `CalendarSwatch`, and `EventPalette`.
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
        /// Blocks in the time grid and selection background washes.
        static let block: CGFloat = 6
        /// Buttons, menus, and fields.
        static let control: CGFloat = 7
    }

    enum Motion {
        static let hover = Animation.easeOut(duration: 0.12)
        static let slide = Animation.snappy(duration: 0.22)
    }

    /// Switch dimensions matching calendar swatch geometry.
    enum Switch {
        static let size = CGSize(width: 36, height: 20)
        static let knob: CGFloat = 14
        static let inset: CGFloat = 3
        static let radius: CGFloat = 7
        static let knobRadius: CGFloat = 4.5
    }

    /// An event as drawn in any view.
    enum Event {
        /// Leading vertical color bar width.
        static let barWidth: CGFloat = 3
        /// Vertical inset between the bar and a block's top/bottom edges.
        static let barInset: CGFloat = 3
        /// Status dot diameter for timed events in the month view.
        static let dot: CGFloat = 7
        static let outline: CGFloat = 1
        static let stripe: CGFloat = 3
        static let stripeSpacing: CGFloat = 8
        static let hollowDotLine: CGFloat = 1.5
        /// Single-line height for `Typeface.event`.
        #if os(macOS)
            static let textLine: CGFloat = 14
        #else
            static let textLine: CGFloat = 16
        #endif
        /// Inset separating adjacent time blocks and grid column lines.
        static let blockInset: CGFloat = 1
        /// Below this width, clip titles without an ellipsis to preserve readable characters.
        static let legibleWidth: CGFloat = 44
        /// Opacity of the source event while dragging.
        static let draggedOpacity = 0.35
    }

    enum Toolbar {
        /// Width reserved for controls beside the period title.
        static let controlsWidth: CGFloat = 384
        /// Additional width required by the "New Event" button title.
        static let newEventWords: CGFloat = 82
        /// Minimum window width to show button text labels.
        static let wordsWidth: CGFloat = 820
        static let titleWidth: ClosedRange<CGFloat> = 80...400
    }

    enum Month {
        static let headerHeight: CGFloat = 28
        static let line: CGFloat = 18
        static let lineSpacing: CGFloat = 2
        static let numberSize: CGFloat = 22
        /// Opacity for events on leading/trailing days outside the current month.
        static let outsideOpacity = 0.55
    }

    enum Grid {
        /// Default hour row height (expands if the window is taller).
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
        /// Leading icon column width (shared by the title's color bar).
        #if os(macOS)
            static let iconColumn: CGFloat = 18
        #else
            static let iconColumn: CGFloat = 24
        #endif
        static let titleBar: CGFloat = 4
        static let rowSpacing: CGFloat = 10
        static let swatch: CGFloat = 10
    }

    /// Popover dimensions for "+N more" overflow lists.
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
        /// Width of each weekday toggle button in weekly recurrence rules.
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
