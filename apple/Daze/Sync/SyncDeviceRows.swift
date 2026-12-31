import DazeFFI
import SwiftUI

/// Displays a device's icon, name, and origin.
struct DeviceLabel: View {
    let device: DeviceView

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: Theme.Space.m) {
            DeviceSymbol(kind: device.kind)
            VStack(alignment: .leading, spacing: Theme.Space.xxs) {
                WrappingLine(spacing: Theme.Space.s) {
                    Text(DeviceWording.name(device.name)).shortenedOnMac(.middle)
                    if device.isThisDevice {
                        Text("This device").font(Theme.Typeface.note).foregroundStyle(.dazeMuted)
                    }
                    if device.isNew { NewBadge() }
                }
                Text(
                    "\(DeviceWording.origin(device.addedBy)), \(Date(ms: device.addedMs), format: .dateTime.year().month().day().hour().minute())"
                )
                .font(Theme.Typeface.note)
                .foregroundStyle(.dazeMuted)
                .fixedSize(horizontal: false, vertical: true)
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

private struct NewBadge: View {
    var body: some View {
        Text("New")
            .font(Theme.Typeface.text(11, .bold, relativeTo: .caption))
            .foregroundStyle(.dazeAccent)
            .padding(.horizontal, 8)
            .padding(.vertical, 2)
            .background(.dazeToday, in: Pill())
    }
}
