import SwiftUI

/// Shared layout metrics and typography. Motion tokens are in `Motion.swift`; colors are in
/// `ThemeColors.swift`, `CalendarTone`, and `EventPalette`.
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
        /// Timed event blocks in the day/week grid.
        #if os(macOS)
            static let block: CGFloat = 10
        #else
            static let block: CGFloat = 13
        #endif
        /// Text fields and the time-ribbon track.
        static let field: CGFloat = 12
        /// Day columns and month cells.
        #if os(macOS)
            static let lane: CGFloat = 16
        #else
            static let lane: CGFloat = 14
        #endif
        /// Top corners of day columns in the time grid.
        #if os(macOS)
            static let laneTop: CGFloat = 16
        #else
            static let laneTop: CGFloat = 22
        #endif
        /// Menus and small panels.
        static let menu: CGFloat = 16
        static let menuRow: CGFloat = 11
        static let panel: CGFloat = 18
        /// Day cells in compact iPhone month view.
        static let cell: CGFloat = 8
        /// Floating event and editor cards.
        static let card: CGFloat = 22
        static let window: CGFloat = 26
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
        /// Spacing between grouped pills.
        static let pillSpacing: CGFloat = 6
    }

    enum Switch {
        static let size = CGSize(width: 42, height: 24)
        static let knob: CGFloat = 16
        static let restingKnob: CGFloat = 12
        static let line: CGFloat = 2
    }

    /// Event rendering metrics.
    enum Event {
        static let outline: CGFloat = 2
        #if os(macOS)
            static let dot: CGFloat = 10
            /// Gift icon size for birthday events.
            static let gift: CGFloat = 14
        #else
            static let dot: CGFloat = 12
            static let gift: CGFloat = 15
        #endif
        /// Single-line height for `Typeface.event`.
        #if os(macOS)
            static let textLine: CGFloat = 15
            static let inset = CGSize(width: 9, height: 6)
        #else
            static let textLine: CGFloat = 18
            static let inset = CGSize(width: 11, height: 7)
        #endif
        /// Leading inset for all-day bar titles and aligned all-day controls.
        static let barInset: CGFloat = 11
        /// Below this width, clip titles without an ellipsis to preserve readable characters.
        static let legibleWidth: CGFloat = 44
        /// Opacity of the source event while dragging.
        static let draggedOpacity = 0.35
    }

    enum Reminder {
        #if os(macOS)
            /// Checkbox diameter on a chip and in a list row.
            static let check: CGFloat = 13
            static let listCheck: CGFloat = 17
            /// Height of a timed reminder in the time grid.
            static let gridChip: CGFloat = 21
        #else
            static let check: CGFloat = 16
            static let listCheck: CGFloat = 22
            static let gridChip: CGFloat = 27
        #endif
        static let stackGap: CGFloat = 2
        static let checkLine: CGFloat = 1.6
        /// Opacity for completed reminders.
        static let doneOpacity = 0.5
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
        /// Top clearance below macOS window traffic-light controls.
        static let topSpace: CGFloat = 56
    }

    enum Toolbar {
        /// Matches standard macOS toolbar title-bar height so traffic-light controls stay centered.
        static let height: CGFloat = 52
        /// Minimum calendar width to show the title label on the New Event button.
        static let wordsWidth: CGFloat = 780
        /// Minimum calendar width to show the segmented view switcher instead of a dropdown menu.
        static let switcherWidth: CGFloat = 720
        /// Leading offset for the sidebar toggle button past the window traffic-light controls.
        static let sidebarButton: CGFloat = 88
        /// Leading offset for the window title past the traffic-light and sidebar buttons when the
        /// sidebar is hidden.
        static let titleBesideButtons: CGFloat = 132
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
            /// Width accommodating a bold "10:52 PM" label with leading margin.
            static let labelWidth: CGFloat = 64
            /// Gap between hour labels and day columns.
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
        /// Width multiplier for today's column relative to other days in week view.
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
        /// Gap between a floating card and its anchor event.
        static let gap: CGFloat = 10
        /// Minimum inset between a floating card and the window edges.
        static let margin: CGFloat = 12
        static let icon: CGFloat = 16
    }

    enum Editor {
        static let width: CGFloat = 432
        static let largeSize = CGSize(width: 860, height: 660)
        static let scheduleWidth: CGFloat = 300
        static let padding: CGFloat = 22
        static let largePadding: CGFloat = 28
        static let sectionSpacing: CGFloat = 15
        /// Single-line row height on iPhone.
        static let row: CGFloat = 56
        static let trackHeight: CGFloat = 52
        /// Hit-target reach near an event edge on the time ribbon for resize drags.
        #if os(macOS)
            static let gripReach: CGFloat = 12
        #else
            static let gripReach: CGFloat = 22
        #endif
        /// Hour row height in the expanded editor's schedule column.
        static let scheduleHour: CGFloat = 42
        /// Calendar count threshold above which the calendar picker switches from pills to a menu.
        static let mostPills = 8
    }

    enum Phone {
        static let margin: CGFloat = 20
        static let dock: CGFloat = 60
        /// Height over which content fades out above the dock.
        static let dockFade: CGFloat = 20
        /// Maximum floating dock width in landscape orientation.
        static let dockWidth: CGFloat = 400
        /// Compact dock height used inside the header on landscape/short screens.
        static let shortDock: CGFloat = 40
        static let shortDockWidth: CGFloat = 250
        static let monthGap: CGFloat = 4
        /// Horizontal margin for the iPhone month grid.
        static let monthMargin: CGFloat = 8
        /// Row height of the month grid in portrait.
        static let monthRow: CGFloat = 50
        static let monthEventRadius: CGFloat = 4
    }

    /// Bundled Figtree (body) and Gabarito (heading) typography.
    enum Typeface {
        #if os(macOS)
            private static let step: CGFloat = 0
        #else
            private static let step: CGFloat = 3
        #endif

        static let body = text(13, .medium)
        static let strong = text(13, .semibold)
        static let note = text(12, .medium, relativeTo: .callout)
        /// Event titles and timestamps.
        #if os(macOS)
            static let event = text(12, .medium, relativeTo: .subheadline)
        #else
            static let event = text(11, .medium, relativeTo: .subheadline)
        #endif
        /// Event labels in compact iPhone week columns.
        static let compactEvent = text(8, .medium, relativeTo: .subheadline)
        static let hour = text(11, .medium, relativeTo: .caption).monospacedDigit()
        static let compactHour = text(8, .medium, relativeTo: .caption).monospacedDigit()
        static let weekday = text(13, .medium, relativeTo: .callout)

        static let windowTitle = heading(27, relativeTo: .title)
        static let agendaTitle = heading(31, relativeTo: .largeTitle)
        static let cardTitle = heading(26, relativeTo: .title)
        static let editorTitle = heading(27, relativeTo: .title)
        static let largeEditorTitle = heading(30, relativeTo: .largeTitle)
        static let phoneTitle = heading(31, relativeTo: .largeTitle)
        /// Compact month title in the iPhone header beside navigation controls.
        static let phoneMonth = heading(25, relativeTo: .title)
        /// Event labels in compact iPhone month cells.
        static let phoneMonthEvent = text(7.5, .semibold, relativeTo: .subheadline)
        static let gridDay = heading(21, relativeTo: .title3)
        static let monthDay = heading(16, relativeTo: .headline)
        static let openTitle = heading(19, relativeTo: .title3)
        static let ribbon = heading(21, relativeTo: .title3)
        static let section = heading(16, relativeTo: .headline)
        static let page = heading(22, relativeTo: .title2)

        /// Monospaced styles for pairing codes and recovery keys.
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
    /// Clips content to a rounded card with drop shadows, adding a 1.5pt border under Increase
    /// Contrast.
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

/// Circular-ended stadium shape using `.circular` corners rather than SwiftUI's continuous
/// `Capsule`.
nonisolated struct Pill: InsettableShape {
    var inset: CGFloat = 0

    func path(in rect: CGRect) -> Path {
        let rect = rect.insetBy(dx: inset, dy: inset)
        let radius = max(0, min(rect.width, rect.height) / 2)
        return Path(roundedRect: rect, cornerRadius: radius, style: .circular)
    }

    func inset(by amount: CGFloat) -> Pill { Pill(inset: inset + amount) }
}
