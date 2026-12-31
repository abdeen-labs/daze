#if os(macOS)
    import SwiftUI

    /// Main macOS window hosting the agenda sidebar, toolbar, calendar content, and floating overlays.
    struct MainWindow: View {
        static let id = "main"

        @Environment(AppModel.self) private var model

        var body: some View {
            @Bindable var model = model
            HStack(spacing: 0) {
                if model.showsAgenda {
                    AgendaPanel()
                        .transition(.move(edge: .leading))
                }
                VStack(spacing: 0) {
                    CalendarToolbar()
                    MainContent()
                }
                .frame(minWidth: 620, maxWidth: .infinity, minHeight: 500, maxHeight: .infinity)
                .overlay(alignment: .bottomTrailing) { UpdatePill() }
            }
            .motion(Theme.Motion.slide, value: model.showsAgenda)
            .background(.dazeWindow)
            .background { TallTitleBar() }
            .overlay(alignment: .topLeading) { SidebarButton() }
            .overlayPreferenceValue(EditorAnchorKey.self) { EditorLayer(anchor: $0) }
            .overlay { ReminderEditorLayer() }
            .editScopePrompt(model.scopePrompter)
            .reminderDeletion(model)
            .question({ Text($0.title) }, presenting: $model.notice) { _ in
                CommandButton("OK") {}
            } message: {
                Text($0.message)
            }
            .floatingHost()
            .ignoresSafeArea(.container, edges: .top)
            .windowToolbarFullScreenVisibility(.onHover)
            .dazeLook(model.appearance)
            .navigationTitle(model.periodTitle)
            .task { await model.start() }
            .focusedSceneValue(\.calendarWindow, model)
        }
    }

    /// Toggles the sidebar while remaining in a fixed position next to the window controls.
    private struct SidebarButton: View {
        @Environment(AppModel.self) private var model

        var body: some View {
            let title: LocalizedStringKey = model.showsAgenda ? "Hide sidebar" : "Show sidebar"
            Button(title, icon: .sidebar) { model.showsAgenda.toggle() }
                .buttonStyle(.dazeIcon)
                .help(model.showsAgenda ? "Hide sidebar (⌘S)" : "Show sidebar (⌘S)")
                .frame(height: Theme.Toolbar.height)
                .padding(.leading, Theme.Toolbar.sidebarButton)
        }
    }

    /// Adds an empty toolbar so the title bar matches the height of `CalendarToolbar`,
    /// vertically aligning the close, minimize, and zoom buttons with the title and controls.
    private struct TallTitleBar: NSViewRepresentable {
        final class TitleBarView: NSView {
            override func viewDidMoveToWindow() {
                super.viewDidMoveToWindow()
                guard let window, window.toolbar == nil else { return }
                window.toolbar = NSToolbar()
                window.toolbarStyle = .unified
                window.titlebarSeparatorStyle = .none
            }

            override func hitTest(_ point: NSPoint) -> NSView? { nil }
        }

        func makeNSView(context: Context) -> TitleBarView { TitleBarView() }
        func updateNSView(_ view: TitleBarView, context: Context) {}
    }

    private struct MainContent: View {
        @Environment(AppModel.self) private var model

        var body: some View {
            if case .failed(let notice) = model.phase {
                VStack(spacing: Theme.Space.m) {
                    Icon(.warning, size: 34).foregroundStyle(.dazeMuted)
                    Text(notice.title).font(Theme.Typeface.page)
                    Text(notice.message)
                        .foregroundStyle(.dazeMuted)
                        .multilineTextAlignment(.center)
                        .frame(maxWidth: 380)
                    Button("Try again") {
                        Task { await model.start() }
                    }
                    .buttonStyle(.dazePrimary)
                    .padding(.top, Theme.Space.m)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                CalendarContentView()
            }
        }
    }

    #if DEBUG
        #Preview("Window") {
            MainWindow()
                .sampleModel()
                .frame(width: 1360, height: 880)
        }
    #endif
#endif
