import SwiftUI

/// Monthly calendar grid for picking a day, with arrow-key navigation and Return to confirm.
struct DayPicker: View {
    let context: DateContext
    let today: Day
    /// Currently selected day.
    let selection: Day?
    /// Optional highlighted day range (e.g., the currently visible week).
    var band: Range<Day>?
    let pick: (Day) -> Void

    @FocusState private var isFocused: Bool
    /// Focused day for keyboard navigation; also determines the displayed month.
    @State private var cursor: Day?
    @State private var showsCursor = false
    @State private var travel = Travel()

    private var shown: Day { cursor ?? selection ?? band?.lowerBound ?? today }

    var body: some View {
        let grid = MonthGrid(containing: shown, in: context)
        VStack(spacing: Theme.Space.m) {
            HStack(spacing: 0) {
                Text(context.format(grid.month.lowerBound, context.style.month(.wide).year()))
                    .font(Theme.Typeface.heading(17, relativeTo: .headline))
                    .accessibilityAddTraits(.isHeader)
                Spacer(minLength: Theme.Space.m)
                Button("Previous month", icon: .left) { move(months: -1) }
                    .help("Previous month")
                Button("Next month", icon: .right) { move(months: 1) }
                    .help("Next month")
            }
            .buttonStyle(DazeButtonStyle(kind: .quiet, size: .small, isIcon: true))
            .padding(.leading, Theme.Space.m)
            VStack(spacing: 1) {
                HStack(spacing: 0) {
                    ForEach(0..<7) { column in
                        let weekday = (grid.weekStarts[0] + column).weekday
                        Text(context.calendar.veryShortStandaloneWeekdaySymbols[weekday - 1])
                            .font(Theme.Typeface.hour)
                            .foregroundStyle(.dazeMuted)
                            .frame(maxWidth: .infinity)
                    }
                }
                .accessibilityHidden(true)
                Pages(travel: travel) { offset in
                    let grid = MonthGrid(
                        containing: shown.firstOfMonth.adding(months: offset), in: context)
                    // Always render six rows so the picker height stays constant across months.
                    VStack(spacing: 1) {
                        ForEach(0..<6) { row in
                            HStack(spacing: 0) {
                                ForEach(0..<7) { column in
                                    dayButton(
                                        grid.weekStarts[0] + (row * 7 + column), grid)
                                }
                            }
                            .background { highlight(from: grid.weekStarts[0] + row * 7) }
                        }
                    }
                }
                .swipesPages(of: travel) { move(months: $0) }
                .motion(Theme.Motion.page, value: travel.page)
            }
        }
        .padding(14)
        .frame(width: Self.width)
        .background(.dazeCard)
        .focusable()
        .focusEffectDisabled()
        .focused($isFocused)
        .onAppear { isFocused = true }
        .onKeyPress(keys: [.leftArrow, .rightArrow, .upArrow, .downArrow]) { press in
            let step =
                switch press.key {
                case .leftArrow: -1
                case .rightArrow: 1
                case .upArrow: -7
                default: 7
                }
            show(shown + step)
            showsCursor = true
            return .handled
        }
        .onKeyPress(.return) {
            pick(shown)
            return .handled
        }
    }

    #if os(macOS)
        static let width: CGFloat = 292
        private static let cell: CGFloat = 34
    #else
        static let width: CGFloat = 340
        private static let cell: CGFloat = 42
    #endif

    private func move(months: Int) { show(shown.firstOfMonth.adding(months: months)) }

    private func show(_ day: Day) {
        if day.firstOfMonth != shown.firstOfMonth { travel.turnPage(by: day > shown ? 1 : -1) }
        cursor = day
    }

    /// Renders a single continuous highlight pill for a week's highlighted range to avoid per-cell seams.
    @ViewBuilder private func highlight(from start: Day) -> some View {
        if let days = band?.clamped(to: start..<start + 7), !days.isEmpty {
            GeometryReader { area in
                let column = area.size.width / 7
                // Inset to match the day cell bounds rather than spanning full column widths.
                let inset = max(0, (column - Self.cell) / 2)
                RoundedRectangle(cornerRadius: Theme.Radius.field)
                    .fill(.dazeHighlight)
                    .frame(width: CGFloat(days.count) * column - 2 * inset)
                    .offset(x: CGFloat(start.distance(to: days.lowerBound)) * column + inset)
            }
        }
    }

    private func dayButton(_ day: Day, _ grid: MonthGrid) -> some View {
        let isChosen = day == selection
        return Button {
            pick(day)
        } label: {
            Text(context.format(day, context.style.day()))
                .font(Theme.Typeface.text(13, day == today || isChosen ? .bold : .medium))
                .monospacedDigit()
                .foregroundStyle(
                    isChosen ? .dazeOnAccent : grid.month.contains(day) ? .dazeInk : .dazeFaint)
                .frame(width: Self.cell, height: Self.cell)
                .background {
                    let shape = RoundedRectangle(cornerRadius: Theme.Radius.field)
                    if isChosen {
                        shape.fill(.dazeAccent)
                    } else if day == today || showsCursor && day == cursor {
                        shape.strokeBorder(
                            .dazeAccent.opacity(day == today ? 1 : 0.5), lineWidth: 2)
                    }
                }
                .frame(maxWidth: .infinity)
                .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .focusable(false)
        .accessibilityLabel(
            context.format(day, context.style.weekday(.wide).month(.wide).day().year()))
        .accessibilityValue(day == today ? Text("Today") : Text(verbatim: ""))
        .accessibilityAddTraits(isChosen ? .isSelected : [])
    }
}

/// Pill button displaying a formatted date that opens a floating `DayPicker`.
struct DateButton: View {
    @State private var isOpen = false

    let label: LocalizedStringKey
    @Binding var day: Day
    let context: DateContext
    let today: Day
    var isShort = false

    var body: some View {
        Button {
            isOpen = true
        } label: {
            Text(words)
        }
        .buttonStyle(.dazeSecondary)
        .accessibilityLabel(label)
        .accessibilityValue(
            context.format(day, context.style.weekday(.wide).month(.wide).day().year()))
        .floating(isPresented: $isOpen) {
            DayPicker(context: context, today: today, selection: day) {
                day = $0
                isOpen = false
            }
            .onKeyPress(.escape) {
                isOpen = false
                return .handled
            }
        }
    }

    private var words: String {
        let style =
            isShort
            ? context.style.weekday(.abbreviated).month(.abbreviated).day()
            : context.style.weekday(.wide).month(.wide).day()
        return context.format(
            day, day.components.year == today.components.year ? style : style.year())
    }
}
