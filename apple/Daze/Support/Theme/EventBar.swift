import SwiftUI

/// Leading vertical color bar used on event chips, time blocks, and detail/editor titles.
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

/// Small calendar color swatch without a checkmark.
struct CalendarSwatchMark: View {
    let color: Color

    var body: some View {
        RoundedRectangle(cornerRadius: Theme.Detail.swatch * 0.3)
            .fill(color)
            .frame(width: Theme.Detail.swatch, height: Theme.Detail.swatch)
            // Align optically with adjacent text baseline.
            .alignmentGuide(.firstTextBaseline) { $0[.bottom] }
    }
}
