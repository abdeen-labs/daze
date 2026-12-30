#if os(macOS)
    import SwiftUI

    /// The menu bar item, which keeps Daze reachable after its window closes. It shows today's
    /// date and opens a small panel with what is coming up.
    struct MenuBarItem: Scene {
        let model: AppModel
        let mainWindow: MainWindowOpener

        var body: some Scene {
            // The binding ignores removal: without the item, a closed window would be the only
            // sign that Daze runs. The initializer without one would quit the app instead.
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

    /// A calendar page with today's date. A system symbol, so it follows the menu bar's tint.
    private struct MenuBarGlyph: View {
        @Environment(AppModel.self) private var model
        @Environment(\.openWindow) private var openWindow

        let mainWindow: MainWindowOpener

        var body: some View {
            let today = model.clock.today
            Image(systemName: "\(today.components.day).calendar")
                .accessibilityLabel(
                    "Daze, \(model.clock.context.format(today, model.clock.context.style.weekday(.wide).month(.wide).day()))"
                )
                .onAppear { mainWindow.adopt(openWindow) }
        }
    }
#endif
