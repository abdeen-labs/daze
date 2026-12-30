#if os(macOS)
    import SwiftUI

    /// Main macOS window hosting the agenda sidebar, toolbar, calendar content, and floating overlays.
    struct MainWindow: View {
        static let id = "main"

        @Environment(AppModel.self) private var model
        @Environment(\.accessibilityReduceMotion) private var reduceMotion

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
            }
            .animation(reduceMotion ? nil : Theme.Motion.slide, value: model.showsAgenda)
            .background(.dazeWindow)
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
            .dazeLook(model.appearance)
            .navigationTitle(model.periodTitle)
            .task { await model.start() }
            .focusedSceneValue(\.calendarWindow, model)
        }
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
