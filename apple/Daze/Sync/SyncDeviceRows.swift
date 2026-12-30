import DazeFFI
import SwiftUI

/// Displays a device's icon, name, origin, and optional status badge.
struct DeviceLabel<Badge: View>: View {
    let name: String
    let addedBy: AddedByView
    let addedMs: Int64
    var kind: DeviceKind?
    var isThisDevice = false
    @ViewBuilder var badge: Badge

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: Theme.Space.m) {
            DeviceSymbol(kind: kind)
            VStack(alignment: .leading, spacing: Theme.Space.xxs) {
                WrappingLine(spacing: Theme.Space.s) {
                    Text(DeviceWording.name(name)).shortenedOnMac(.middle)
                    if isThisDevice {
                        Text("This device").font(Theme.Typeface.note).foregroundStyle(.dazeMuted)
                    }
                    badge
                }
                Text(
                    "\(DeviceWording.origin(addedBy)), \(Date(ms: addedMs), format: .dateTime.year().month().day().hour().minute())"
                )
                .font(Theme.Typeface.note)
                .foregroundStyle(.dazeMuted)
                .fixedSize(horizontal: false, vertical: true)
            }
        }
        .accessibilityElement(children: .combine)
    }
}

extension DeviceLabel where Badge == EmptyView {
    init(_ device: ListedDeviceView, kind: DeviceKind? = nil, isThisDevice: Bool = false) {
        self.init(
            name: device.name, addedBy: device.addedBy, addedMs: device.addedMs, kind: kind,
            isThisDevice: isThisDevice, badge: { EmptyView() })
    }
}

/// Displays an unapproved device reported only by the server.
struct UnlistedDeviceLabel: View {
    let device: UnlistedDeviceView

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: Theme.Space.m) {
            DeviceSymbol(kind: device.kind)
            VStack(alignment: .leading, spacing: Theme.Space.xxs) {
                Text(device.kind == .mac ? "Unapproved Mac" : "Unapproved iPhone")
                Text(
                    "Reported by server since \(Date(ms: device.addedMs), format: .dateTime.year().month().day().hour().minute())"
                )
                .font(Theme.Typeface.note)
                .foregroundStyle(.dazeMuted)
            }
        }
        .accessibilityElement(children: .combine)
    }
}

private struct DeviceSymbol: View {
    @ScaledMetric(relativeTo: .body) private var width = 20 as CGFloat

    let kind: DeviceKind?

    var body: some View {
        Icon(icon)
            .foregroundStyle(.dazeMuted)
            .frame(width: width)
    }

    private var icon: DazeIcon {
        switch kind {
        case .mac: .laptop
        case .iphone: .phone
        case nil: .question
        }
    }
}

/// Accent badge highlighting a device's status.
struct DeviceBadge: View {
    let text: LocalizedStringKey

    init(_ text: LocalizedStringKey) { self.text = text }

    var body: some View {
        Text(text)
            .font(Theme.Typeface.text(11, .bold, relativeTo: .caption))
            .foregroundStyle(.dazeAccent)
            .padding(.horizontal, 8)
            .padding(.vertical, 2)
            .background(.dazeToday, in: Pill())
    }
}
