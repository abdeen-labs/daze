import SwiftUI

/// The full-strength band of an event's color, at the leading edge of chips, blocks and the
/// title in details and the editor. It is the same shape as the bands in the app's icon.
struct EventBar: View {
    let color: Color
    var width = Theme.Event.barWidth

    var body: some View {
        Capsule()
            .fill(color)
            .frame(width: width)
            .accessibilityHidden(true)
    }
}

/// Which calendar something is in: the sidebar's swatch, smaller and without a checkmark.
struct CalendarSwatchMark: View {
    let color: Color

    var body: some View {
        RoundedRectangle(cornerRadius: Theme.Detail.swatch * 0.3)
            .fill(color)
            .frame(width: Theme.Detail.swatch, height: Theme.Detail.swatch)
            // Centered on the text beside it, which would otherwise sit above it.
            .alignmentGuide(.firstTextBaseline) { $0[.bottom] }
    }
}
