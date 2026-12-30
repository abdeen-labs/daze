#if os(iOS)
    import SwiftUI

    /// Horizontal swipe pager for day/week/month pages, keyed by each page's first day.
    struct DayPager<Page: View>: View {
        let position: PhonePosition
        let context: DateContext
        @ViewBuilder let page: (Day) -> Page

        private struct Strip: Hashable {
            let width: CGFloat
            let mode: PhoneViewMode
            let isWide: Bool
        }

        var body: some View {
            GeometryReader { proxy in
                if proxy.size.width > 0 {
                    PageStrip(
                        position: position, context: context, width: proxy.size.width, page: page
                    )
                    // Rebuild strip when width, view mode, or wide layout changes so page offsets
                    // and spans stay consistent.
                    .id(
                        Strip(
                            width: proxy.size.width, mode: position.mode, isWide: position.isWide))
                }
            }
        }
    }

    /// Horizontal virtualized page strip rendering only adjacent pages. Positions are computed
    /// explicitly because LazyHStack estimates offscreen widths and lands on the wrong offset.
    private struct PageStrip<Page: View>: View {
        /// Pages reachable in one swipe in each direction. Rebuilt when scrolling stops near an edge.
        private static var reach: Int { 200 }

        @Environment(PhoneCalendar.self) private var phone
        @State private var pages: [Day]
        @State private var scroll: ScrollPosition
        /// Index of the currently centered page.
        @State private var index: Int

        private let position: PhonePosition
        private let context: DateContext
        private let width: CGFloat
        private let page: (Day) -> Page

        init(
            position: PhonePosition, context: DateContext, width: CGFloat,
            page: @escaping (Day) -> Page
        ) {
            self.position = position
            self.context = context
            self.width = width
            self.page = page
            pages = position.pages(around: Self.reach, in: context)
            index = Self.reach
            scroll = ScrollPosition(x: CGFloat(Self.reach) * width)
        }

        var body: some View {
            ScrollView(.horizontal) {
                ZStack(alignment: .topLeading) {
                    Color.clear.frame(width: CGFloat(pages.count) * width)
                    ForEach(near, id: \.day) { near in
                        page(near.day)
                            .frame(width: width)
                            .offset(x: CGFloat(near.index) * width)
                            .accessibilityHidden(near.index != index)
                    }
                }
            }
            .scrollTargetBehavior(PageSnap(width: width))
            .scrollPosition($scroll)
            .scrollIndicators(.hidden)
            // Clip horizontal overflow in landscape so adjacent pages don't peek into safe-area margins.
            .clipShape(PageColumn())
            .onScrollGeometryChange(for: Int.self) { [width] geometry in
                Int((geometry.contentOffset.x / width).rounded())
            } action: { _, new in
                index = min(max(new, 0), pages.count - 1)
            }
            .onScrollPhaseChange { last, phase in
                // Ignore the initial idle phase reported before any user scroll.
                guard phase == .idle, last != .idle else { return }
                phone.turned(to: pages[index])
                if index < 10 || index > pages.count - 10 { renew() }
            }
            .onChange(of: current) {
                guard current != pages[index] else { return }
                if let target = pages.firstIndex(of: current) {
                    index = target
                    scroll.scrollTo(x: CGFloat(target) * width)
                } else {
                    renew()
                }
            }
        }

        private var current: Day { position.page(in: context).lowerBound }

        private var near: [(index: Int, day: Day)] {
            (index - 1...index + 1).filter(pages.indices.contains).map { ($0, pages[$0]) }
        }

        private func renew() {
            pages = phone.position.pages(around: Self.reach, in: context)
            index = Self.reach
            scroll.scrollTo(x: CGFloat(Self.reach) * width)
        }
    }

    /// Custom page-snapping behavior (max one page per swipe) using the container width rather
    /// than full screen width.
    nonisolated struct PageSnap: ScrollTargetBehavior {
        let width: CGFloat

        func updateTarget(_ target: inout ScrollTarget, context: TargetContext) {
            target.rect.origin.x = rest(
                near: target.rect.minX, from: context.originalTarget.rect.minX)
        }

        func rest(near x: CGFloat, from start: CGFloat) -> CGFloat {
            let first = (start / width).rounded()
            return min(max((x / width).rounded(), first - 1), first + 1) * width
        }
    }

    /// Clips horizontally to the page width while allowing vertical overflow under translucent bars.
    private nonisolated struct PageColumn: Shape {
        func path(in rect: CGRect) -> Path { Path(rect.insetBy(dx: 0, dy: -400)) }
    }
#endif
