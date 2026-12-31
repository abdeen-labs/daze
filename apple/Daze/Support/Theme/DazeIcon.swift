import SwiftUI

/// App icon catalog. Each raw value matches the asset name in `Assets.xcassets/Icons` and Tabler
/// Icons (outline SVG), except `settings` which uses Phosphor bold because Tabler's icon has three
/// sliders.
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
    case menuBar = "layout-navbar"
    case sidebar = "layout-sidebar"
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
    case download = "circle-arrow-down"
    case question = "help-circle"
    case no = "circle-x"
    case waiting = "circle-dashed"
    case robot
    case copy
    case backspace
    case gift

    var image: Image { Image("Icons/\(rawValue)") }

    /// Directional icons that mirror in right-to-left layouts.
    fileprivate var followsReading: Bool { self == .left || self == .right }
}

/// Renders a `DazeIcon` using the foreground style, scaled with Dynamic Type.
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
            // Align visually with surrounding text baseline.
            .alignmentGuide(.firstTextBaseline) { $0.height * 0.78 }
            .alignmentGuide(.lastTextBaseline) { $0.height * 0.78 }
            .accessibilityHidden(true)
    }
}

extension View {
    /// Prepends a gift icon to birthday event titles.
    func giftForBirthday(_ isBirthday: Bool, size: CGFloat = Theme.Event.gift) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: size * 0.35) {
            if isBirthday { Icon(.gift, size: size) }
            self
        }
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

/// Displays only the icon while exposing the label title to VoiceOver. Required because SwiftUI's
/// `.iconOnly` reads the image's accessibility label, which `Icon` hides.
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
