import SwiftUI

/// Position of a section heading relative to the bottom of its scroll view. While its layout
/// position is below the viewport, it pins to the bottom edge.
nonisolated struct PinnedHeading: Equatable, Sendable {
    /// Distance from the bottom of the viewport to the bottom of the heading's layout position;
    /// negative once the heading scrolls into view.
    var below: CGFloat

    /// Upward offset applied to pin the heading to the bottom edge.
    var lift: CGFloat { max(below, 0) }
    var isPinned: Bool { below > 0 }

    /// Opacity of the gradient mask above the pinned heading over scrolling content. Reaches 0 as
    /// the heading returns to its layout position.
    var fadeAbove: CGFloat { min(lift / EdgeFade.length, 1) }

    /// Scale factor for the scroll view's bottom edge fade, suppressing it while pinned and
    /// restoring it as the heading scrolls up.
    var edgeFadeLimit: CGFloat { min(max(-below / EdgeFade.length, 0), 1) }
}

nonisolated extension PinnedHeading {
    init(_ proxy: GeometryProxy) {
        below = proxy.bounds(of: .scrollView).map { proxy.size.height - $0.maxY } ?? 0
    }

    /// Clamped copy of the position so scrolling beyond the fade range avoids redundant state
    /// updates.
    var rounded: Self {
        Self(below: min(max(below, -EdgeFade.length), EdgeFade.length))
    }
}

/// Section heading above the agenda's reminders (e.g., "Reminders 7"). Pins to the bottom edge
/// while below the viewport and scrolls to the reminders section when clicked.
struct PinnedRemindersHeading: View {
    /// Scroll anchor offset above the heading to clear the list's top edge fade.
    nonisolated static let scrollTarget = "reminders"

    @State private var isHovered = false

    /// Number of incomplete reminders.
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
        // Opaque backing to mask scrolling events behind the pinned heading.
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
