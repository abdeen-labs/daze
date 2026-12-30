#if os(macOS)
    import SwiftUI

    /// Persistent menu bar extra displaying today's date and opening the upcoming-events panel.
    struct MenuBarItem: Scene {
        let model: AppModel
        let mainWindow: MainWindowOpener

        var body: some Scene {
            // Constant true keeps the item inserted; omitting `isInserted` would let closing windows quit the app.
            MenuBarExtra(isInserted: .constant(true)) {
                MenuBarPanel(mainWindow: mainWindow)
                    .environment(model)
            } label: {
                MenuBarGlyph(mainWindow: mainWindow)
                    .environment(model)
            }
            .menuBarExtraStyle(.window)
        }
    }

    /// Menu bar label showing the calendar icon and today's day number.
    private struct MenuBarGlyph: View {
        @Environment(AppModel.self) private var model
        @Environment(\.openWindow) private var openWindow

        let mainWindow: MainWindowOpener

        var body: some View {
            let today = model.clock.today
            HStack(spacing: 3) {
                Image(nsImage: Self.icon)
                Text(today.components.day, format: .number)
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(
                "Daze, \(model.clock.context.format(today, model.clock.context.style.weekday(.wide).month(.wide).day()))"
            )
            .onAppear { mainWindow.adopt(openWindow) }
        }

        /// MenuBarExtra renders NSImage at its intrinsic point size regardless of SwiftUI frame modifiers.
        private static let icon: NSImage = {
            let image = NSImage(named: "Icons/\(DazeIcon.calendar.rawValue)")?.copy() as? NSImage
            image?.size = NSSize(width: 17, height: 17)
            image?.isTemplate = true
            return image ?? NSImage()
        }()
    }
#endif
