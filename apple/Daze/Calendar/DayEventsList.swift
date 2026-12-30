#if os(macOS)
    import DazeFFI
    import SwiftUI

    /// Everything on one day, for the popover behind "+N more".
    struct DayEventsList: View {
        @Environment(AppModel.self) private var model
        @ScaledMetric(relativeTo: .subheadline) private var lineHeight: CGFloat = 20
        @State private var contentHeight: CGFloat = 100

        let day: Day
        let occurrences: [OccurrenceView]

        var body: some View {
            let context = model.clock.context
            VStack(alignment: .leading, spacing: Theme.Space.m) {
                Text(context.format(day, context.style.weekday(.wide).month(.wide).day()))
                    .font(.headline)
                    .padding(.horizontal, Theme.Space.l)
                ScrollView {
                    VStack(spacing: Theme.Space.xxs) {
                        ForEach(occurrences, id: \.id) { occurrence in
                            row(occurrence, context)
                                .frame(height: lineHeight)
                        }
                    }
                    .padding(.horizontal, Theme.Space.m)
                    .onGeometryChange(for: CGFloat.self, of: \.size.height) { contentHeight = $0 }
                }
                .frame(height: min(contentHeight, Theme.DayList.maxHeight))
                .scrollBounceBehavior(.basedOnSize)
            }
            .padding(.vertical, Theme.Space.l)
            .frame(width: Theme.DayList.width)
        }

        private func row(_ occurrence: OccurrenceView, _ context: DateContext) -> some View {
            let anchor = DetailPresentation.Anchor.list(day: day)
            let isSelected = occurrence.id == model.selectedOccurrenceID
            let item = LayoutItem(occurrence, in: context)
            // On later days of a long event its start time would read as today's.
            let showsTime = occurrence.allDay == nil && item.days.lowerBound == day
            return EventChip(
                title: occurrence.displayTitle, hex: occurrence.color,
                treatment: occurrence.treatment,
                time: showsTime ? context.compactTime(ms: occurrence.startMs) : nil,
                isBar: item.isBar, isSelected: isSelected,
                continuesBefore: item.days.lowerBound < day,
                continuesAfter: item.days.upperBound > day)
                .eventInteraction(
                    occurrence, on: day, anchor: anchor, isSelected: isSelected,
                    isDetailOpen: model.openDetail
                        == DetailPresentation(occurrenceID: occurrence.id, anchor: anchor))
        }
    }
#endif
