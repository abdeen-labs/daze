import SwiftUI

/// The icons Daze uses. Each raw value is the icon's name in Tabler Icons and in
/// `Assets.xcassets/Icons`. To add one, copy its outline SVG from the Tabler package unchanged.
/// Only `settings` is from Phosphor (its bold weight), because Tabler's has three lines.
nonisolated enum DazeIcon: String, CaseIterable, Sendable {
    case left = "chevron-left"
    case right = "chevron-right"
    case down = "chevron-down"
    case up = "chevron-up"
    case plus
    case minus
    case close = "x"
    case check
    case more = "dots"
    case grow = "arrows-diagonal"
    case shrink = "arrows-diagonal-minimize-2"
    case refresh
    case calendar
    case clock
    case `repeat`
    case bell
    case bellOff = "bell-off"
    case day = "square"
    case week = "tallymark-4"
    case month = "grid-dots"
    case list = "align-left"
    case ribbon = "timeline"
    case pin = "map-pin"
    case video
    case people = "users"
    case person = "user"
    case clip = "paperclip"
    case link
    case notes
    case tag
    case globe = "world"
    case eye
    case busy = "circle-half-2"
    case room = "door"
    case search
    case settings = "sliders-horizontal"
    case pencil
    case trash
    case scan
    case palette
    case personAdd = "user-plus"
    case devices
    case laptop = "device-laptop"
    case phone = "device-mobile"
    case sync = "refresh-dot"
    case offline = "cloud-off"
    case building
    case warning = "alert-triangle"
    case alert = "alert-circle"
    case info = "info-circle"
    case done = "circle-check"
    case question = "help-circle"
    case no = "circle-x"
    case waiting = "circle-dashed"

    var image: Image { Image("Icons/\(rawValue)") }

    /// Arrows that point the way text runs turn around in right-to-left languages.
    fileprivate var followsReading: Bool { self == .left || self == .right }
}

/// A `DazeIcon` in the color of the text around it, which grows with the text size.
struct Icon: View {
    @ScaledMetric(relativeTo: .body) private var scale: CGFloat = 1

    private let icon: DazeIcon
    private let size: CGFloat

    init(_ icon: DazeIcon, size: CGFloat = 18) {
        self.icon = icon
        self.size = size
    }

    var body: some View {
        icon.image
            .resizable()
            .frame(width: size * scale, height: size * scale)
            .flipsForRightToLeftLayoutDirection(icon.followsReading)
            // Sits on a line of text the way a letter does, a little below the baseline.
            .alignmentGuide(.firstTextBaseline) { $0.height * 0.78 }
            .alignmentGuide(.lastTextBaseline) { $0.height * 0.78 }
            .accessibilityHidden(true)
    }
}

extension Label where Title == Text, Icon == Daze.Icon {
    init(_ title: LocalizedStringKey, icon: DazeIcon) {
        self.init { Text(title) } icon: { Daze.Icon(icon) }
    }

    @_disfavoredOverload
    init(_ title: some StringProtocol, icon: DazeIcon) {
        self.init { Text(title) } icon: { Daze.Icon(icon) }
    }
}

extension Button where Label == SwiftUI.Label<Text, Icon> {
    init(
        _ title: LocalizedStringKey, icon: DazeIcon, role: ButtonRole? = nil,
        action: @escaping () -> Void
    ) {
        self.init(role: role, action: action) { SwiftUI.Label(title, icon: icon) }
    }
}

/// Draws only the icon and gives VoiceOver the title. The system's icon-only style takes the name
/// from the icon, and Daze's icons have none.
struct IconOnlyLabelStyle: LabelStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.icon
            .accessibilityElement(children: .ignore)
            .accessibilityLabel { _ in configuration.title }
    }
}

extension LabelStyle where Self == IconOnlyLabelStyle {
    static var dazeIconOnly: IconOnlyLabelStyle { IconOnlyLabelStyle() }
}
