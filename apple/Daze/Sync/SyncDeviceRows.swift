import DazeFFI
import SwiftUI

/// What a list says about one device, whether it comes from the account's devices or from a
/// removal's plan.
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
                ControlRow(spacing: Theme.Space.s) {
                    Text(DeviceWording.name(name)).shortenedOnMac(.middle)
                    if isThisDevice {
                        Text("This device").font(.caption).foregroundStyle(.secondary)
                    }
                    badge
                }
                Text(
                    "\(DeviceWording.origin(addedBy)), \(Date(ms: addedMs), format: .dateTime.year().month().day().hour().minute())"
                )
                .font(.caption)
                .foregroundStyle(.secondary)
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

/// A device that only the server lists, of which nobody knows a name.
struct UnlistedDeviceLabel: View {
    let device: UnlistedDeviceView

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: Theme.Space.m) {
            DeviceSymbol(kind: device.kind)
            VStack(alignment: .leading, spacing: Theme.Space.xxs) {
                Text(device.kind == .mac ? "Unapproved Mac" : "Unapproved iPhone")
                Text(
                    "Since \(Date(ms: device.addedMs), format: .dateTime.year().month().day().hour().minute()), says the server"
                )
                .font(.caption)
                .foregroundStyle(.secondary)
            }
        }
        .accessibilityElement(children: .combine)
    }
}

private struct DeviceSymbol: View {
    @ScaledMetric(relativeTo: .body) private var width = Theme.Detail.iconColumn

    let kind: DeviceKind?

    var body: some View {
        Image(systemName: symbol)
            .foregroundStyle(.secondary)
            .frame(width: width)
            .accessibilityHidden(true)
    }

    private var symbol: String {
        switch kind {
        case .mac: "laptopcomputer"
        case .iphone: "iphone"
        case nil: "questionmark.square.dashed"
        }
    }
}

/// A word that sets a device apart.
struct DeviceBadge: View {
    let text: LocalizedStringKey

    init(_ text: LocalizedStringKey) { self.text = text }

    var body: some View {
        Text(text)
            .font(.caption.weight(.semibold))
            .foregroundStyle(.dazeAccentInk)
    }
}
