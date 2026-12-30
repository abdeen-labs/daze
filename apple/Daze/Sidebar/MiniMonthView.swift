#if os(macOS)
    import SwiftUI

    /// A small month for getting around. It follows the main view, and its arrows look at
    /// other months without moving it.
    struct MiniMonthView: View {
        @Environment(AppModel.self) private var model
        /// The month being looked at, by any day in it. Nil follows the main view.
        @State private var browsing: Day?

        var body: some View {
            let context = model.clock.context
            let grid = MonthGrid(containing: browsing ?? model.focusedDay, in: context)
            VStack(spacing: 4) {
                HStack(spacing: 2) {
                    Text(
                        context.format(
                            grid.month.lowerBound, context.style.month(.wide).year()))
                        .font(.headline)
                        .lineLimit(1)
                        .minimumScaleFactor(0.8)
                    Spacer(minLength: 4)
                    MonthStepButton("Previous Month", systemImage: "chevron.left") {
                        browsing = grid.month.lowerBound.adding(months: -1)
                    }
                    MonthStepButton("Next Month", systemImage: "chevron.right") {
                        browsing = grid.month.lowerBound.adding(months: 1)
                    }
                }
                .padding(.leading, 4)
                Grid(horizontalSpacing: 0, verticalSpacing: 1) {
                    GridRow {
                        ForEach(0..<7) { column in
                            let weekday = (grid.weekStarts[0] + column).weekday
                            Text(context.calendar.veryShortStandaloneWeekdaySymbols[weekday - 1])
                                .font(.caption2)
                                .foregroundStyle(.secondary)
                                .frame(maxWidth: .infinity)
                        }
                    }
                    .accessibilityHidden(true)
                    // Always six rows, so the calendars below don't shift from month to month.
                    ForEach(0..<6) { row in
                        GridRow {
                            ForEach(0..<7) { column in
                                let day = grid.weekStarts[0] + (row * 7 + column)
                                MiniDayButton(
                                    day: day, isInMonth: grid.month.contains(day),
                                    isToday: day == model.clock.today,
                                    isSelected: day == model.selectedDay,
                                    isInPeriod: model.periodDays.contains(day),
                                    startsBand: column == 0 || day == model.periodDays.lowerBound,
                                    endsBand: column == 6 || day + 1 == model.periodDays.upperBound)
                            }
                        }
                    }
                }
            }
            .onChange(of: model.focusedDay) { browsing = nil }
        }
    }

    private struct MonthStepButton: View {
        let title: LocalizedStringKey
        let systemImage: String
        let action: () -> Void

        init(_ title: LocalizedStringKey, systemImage: String, action: @escaping () -> Void) {
            self.title = title
            self.systemImage = systemImage
            self.action = action
        }

        var body: some View {
            Button(action: action) {
                Label(title, systemImage: systemImage)
                    .labelStyle(.iconOnly)
                    .font(.caption)
                    .fontWeight(.semibold)
            }
            .buttonStyle(DazeButtonStyle(kind: .quiet, size: .small, isIcon: true))
            .help(title)
        }
    }

    private struct MiniDayButton: View {
        @Environment(AppModel.self) private var model
        @ScaledMetric(relativeTo: .caption) private var size: CGFloat = 20

        let day: Day
        let isInMonth: Bool
        let isToday: Bool
        let isSelected: Bool
        /// Part of the period the main view shows, drawn as a band across each week.
        let isInPeriod: Bool
        let startsBand: Bool
        let endsBand: Bool

        var body: some View {
            let context = model.clock.context
            Button {
                model.go(to: day)
            } label: {
                Text(context.format(day, context.style.day()))
                    .font(.caption)
                    .monospacedDigit()
                    .fontWeight(isToday ? .bold : .regular)
                    .foregroundStyle(numberStyle)
                    .frame(width: size, height: size)
                    .background {
                        if isToday { Circle().fill(.dazeAccent) }
                    }
                    .overlay {
                        if isSelected, !isToday { Circle().strokeBorder(.dazeAccentInk, lineWidth: 1.5) }
                    }
                    .frame(maxWidth: .infinity)
                    .background { if isInPeriod { band } }
                    .contentShape(.rect)
            }
            .buttonStyle(.plain)
            .accessibilityLabel(
                context.format(day, context.style.weekday(.wide).month(.wide).day().year()))
            .accessibilityValue(isToday ? Text("Today") : Text(verbatim: ""))
            .accessibilityAddTraits(isSelected ? .isSelected : [])
        }

        private var band: some View {
            let leading: CGFloat = startsBand ? size / 2 : 0
            let trailing: CGFloat = endsBand ? size / 2 : 0
            return UnevenRoundedRectangle(
                topLeadingRadius: leading, bottomLeadingRadius: leading,
                bottomTrailingRadius: trailing, topTrailingRadius: trailing)
                .fill(.primary.opacity(0.1))
        }

        private var numberStyle: AnyShapeStyle {
            if isToday { return AnyShapeStyle(.white) }
            return isInMonth ? AnyShapeStyle(.primary) : AnyShapeStyle(.tertiary)
        }
    }
#endif
