#if os(iOS)
    import SwiftUI

    /// Seven-day horizontal date strip for quick day selection in the iOS editor.
    struct WeekStrip: View {
        @Binding var day: Day
        let context: DateContext
        let today: Day
        /// One line per day, for landscape.
        var isShort = false

        var body: some View {
            let start = context.startOfWeek(containing: day)
            HStack(spacing: Theme.Phone.monthGap) {
                ForEach(start..<start + 7) { tile($0) }
            }
            .dynamicTypeSize(...DynamicTypeSize.xxLarge)
            .sensoryFeedback(.selection, trigger: day)
            .accessibilityElement(children: .contain)
        }

        private func tile(_ tileDay: Day) -> some View {
            let isSelected = tileDay == day
            let shape = RoundedRectangle(cornerRadius: Theme.Radius.lane)
            let layout =
                isShort
                ? AnyLayout(HStackLayout(spacing: Theme.Space.s)) : AnyLayout(VStackLayout(spacing: 1))
            return Button {
                day = tileDay
            } label: {
                layout {
                    Text(context.format(tileDay, context.style.weekday(.abbreviated)))
                        .font(Theme.Typeface.text(9, .medium, relativeTo: .caption))
                        .foregroundStyle(isSelected ? .dazeOnAccent : .dazeMuted)
                    Text(context.format(tileDay, context.style.day()))
                        .font(Theme.Typeface.heading(15, relativeTo: .headline))
                        .foregroundStyle(isSelected ? .dazeOnAccent : .dazeInk)
                }
                .lineLimit(1)
                .minimumScaleFactor(0.7)
                .frame(maxWidth: .infinity, minHeight: isShort ? 36 : 56)
                .background {
                    shape.fill(isSelected ? .dazeAccent : .dazeLane)
                    if tileDay == today, !isSelected {
                        shape.strokeBorder(.dazeAccent, lineWidth: 2)
                    }
                }
                .contentShape(.rect)
                .animation(Theme.Motion.hover, value: isSelected)
            }
            .buttonStyle(PressStyle())
            .accessibilityLabel(PhoneDayWording.name(of: tileDay, isToday: tileDay == today, in: context))
            .accessibilityAddTraits(isSelected ? .isSelected : [])
        }
    }
#endif
