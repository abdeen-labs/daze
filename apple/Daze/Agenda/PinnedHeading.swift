import SwiftUI

/// Where a section heading sits relative to the bottom of its scroll view. While its natural place
/// is below the visible part, it is drawn at the bottom edge instead.
nonisolated struct PinnedHeading: Equatable, Sendable {
    /// Distance from the bottom of the visible part down to the bottom of the heading's natural
    /// place; negative once the heading has scrolled into view.
    var below: CGFloat

    /// How far to raise the heading from its natural place.
    var lift: CGFloat { max(below, 0) }
    var isPinned: Bool { below > 0 }

    /// Strength of the fade above the pinned heading, over the content that continues behind it.
    /// It ends as the heading reaches its natural place.
    var fadeAbove: CGFloat { min(lift / EdgeFade.length, 1) }

    /// Limit on the scroll view's own bottom fade, so the heading stays crisp while pinned and the
    /// fade returns as the heading moves up.
    var edgeFadeLimit: CGFloat { min(max(-below / EdgeFade.length, 0), 1) }
}

nonisolated extension PinnedHeading {
    init(_ proxy: GeometryProxy) {
        below = proxy.bounds(of: .scrollView).map { proxy.size.height - $0.maxY } ?? 0
    }

    /// The same position with distances that no longer change the appearance cut off, so that
    /// scrolling far from the heading causes no updates.
    var rounded: Self {
        Self(below: min(max(below, -EdgeFade.length), EdgeFade.length))
    }
}

/// "Reminders 7" above the agenda's reminders. While it is below the visible part of the list, it
/// stays at the bottom and scrolls to the reminders when clicked.
struct PinnedRemindersHeading: View {
    /// Layout position that leaves room above the heading for the list's top fade.
    nonisolated static let scrollTarget = "reminders"

    @State private var isHovered = false

    /// Reminders still to do.
    let count: Int
    @Binding var position: PinnedHeading?
    let scroll: () -> Void

    var body: some View {
        let isPinned = position?.isPinned == true
        Button(action: scroll) {
            HStack(spacing: Theme.Space.xs) {
                Text("Reminders")
                Text(count, format: .number).foregroundStyle(.dazeFaint)
            }
            .font(Theme.Typeface.strong)
            .foregroundStyle(.dazeMuted)
            .padding(.horizontal, Theme.Agenda.margin)
            .frame(maxWidth: .infinity, minHeight: Theme.Agenda.row, alignment: .leading)
            .background {
                Pill().fill(.dazeInk.opacity(isPinned && isHovered ? 0.05 : 0))
                    .animation(Theme.Motion.hover, value: isHovered)
            }
            .contentShape(.rect)
        }
        .buttonStyle(PressStyle())
        .focusRing(Pill())
        .disabled(!isPinned)
        .onHover { isHovered = $0 }
        .accessibilityRepresentation {
            if isPinned {
                Button("Reminders", action: scroll)
                    .accessibilityValue(Text(count, format: .number))
                    .accessibilityHint("Scrolls to your reminders")
            } else {
                Text("Reminders")
                    .accessibilityValue(Text(count, format: .number))
                    .accessibilityAddTraits(.isHeader)
            }
        }
        // Covers the events that continue behind the pinned heading.
        .background(.dazeToday)
        .background(alignment: .top) {
            Rectangle().fill(.dazeToday)
                .mask { LinearGradient(colors: [.clear, .black], startPoint: .top, endPoint: .bottom) }
                .frame(height: EdgeFade.length)
                .alignmentGuide(.top) { $0[.bottom] }
                .opacity(Double(position?.fadeAbove ?? 0))
                .allowsHitTesting(false)
        }
        .visualEffect { content, proxy in content.offset(y: -PinnedHeading(proxy).lift) }
        .onGeometryChange(for: PinnedHeading.self, of: { PinnedHeading($0).rounded }) { position = $0 }
        .onDisappear { position = nil }
        .background(alignment: .top) {
            Color.clear
                .frame(height: 1)
                .alignmentGuide(.top) { _ in EdgeFade.length }
                .id(Self.scrollTarget)
        }
    }
}
