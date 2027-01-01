#if os(macOS)
    import SwiftUI

    /// Corner status pill displaying software update progress and actions in the main window.
    struct UpdatePill: View {
        @Environment(AppModel.self) private var model

        var body: some View {
            let updates = model.updates
            ZStack(alignment: .bottomTrailing) {
                if updates.stage != .idle {
                    // Pass value snapshots so the capsule retains its text during the removal transition.
                    UpdateCapsule(
                        stage: updates.stage, title: updates.title, update: updates.update,
                        action: updates.action, canAct: updates.canAct,
                        close: updates.close
                    )
                    .transition(
                        .asymmetric(
                            insertion: .move(edge: .bottom).combined(with: .opacity),
                            removal: AnyTransition(GrowTransition(scale: 0.94))))
                }
            }
            .padding(Theme.Space.xl)
            .motion(
                updates.stage == .idle ? Theme.Motion.leave : Theme.Motion.appear,
                value: updates.stage == .idle
            )
            .onChange(of: updates.title) { _, title in
                if !title.isEmpty { AccessibilityNotification.Announcement(title).post() }
            }
        }
    }

    extension AppModel {
        /// Opens the main window to display the update pill and starts an update check.
        func checkForUpdates(_ openWindow: OpenWindowAction) {
            openWindow(id: MainWindow.id)
            updates.check()
        }
    }

    private struct UpdateCapsule: View {
        private static let height: CGFloat = 40

        let stage: UpdateModel.Stage
        let title: String
        let update: AvailableUpdate?
        let action: (title: String, run: () -> Void)?
        let canAct: Bool
        let close: () -> Void

        @State private var showsDetails = false
        // Measured width of the active row so the capsule animates smoothly across stage transitions.
        @State private var width: CGFloat?

        var body: some View {
            ZStack(alignment: .leading) {
                row
                    .id(title)
                    .transition(.blurReplace)
                    .onGeometryChange(for: CGFloat.self, of: \.size.width) { new in
                        if width == nil {
                            width = new
                        } else {
                            Theme.Motion.run(Theme.Motion.page) { width = new }
                        }
                    }
            }
            .frame(width: width, height: Self.height, alignment: .leading)
            .background(.dazeCard)
            .floatingCard(cornerRadius: Self.height / 2)
            .motion(Theme.Motion.page, value: title)
            .floating(isPresented: $showsDetails, edge: .trailing) {
                UpdateDetails(notes: notes, problem: problem)
            }
            .onChange(of: title) { showsDetails = false }
            .accessibilityElement(children: .contain)
            .accessibilityLabel("Software update")
        }

        private var row: some View {
            HStack(spacing: Theme.Space.m) {
                HStack(spacing: Theme.Space.s) {
                    mark.frame(width: 18, height: 18)
                    if notes == nil && problem == nil {
                        Text(title)
                    } else {
                        Button(title) { showsDetails.toggle() }
                            .buttonStyle(UpdateTitleStyle())
                            .help(problem == nil ? "What’s new" : "Error details")
                    }
                }
                if case .downloading(let fraction) = stage {
                    Text(fraction, format: .percent.precision(.fractionLength(0)))
                        .monospacedDigit()
                        .foregroundStyle(.dazeMuted)
                        .contentTransition(.numericText(value: fraction))
                        .motion(Theme.Motion.slide, value: fraction)
                        // Reserve width for "100%" to prevent layout jitter.
                        .frame(minWidth: 36, alignment: .trailing)
                }
                // Stages with a primary action are always dismissible.
                if canClose {
                    HStack(spacing: Theme.Space.xxs) {
                        if let action {
                            Button(action.title, action: action.run)
                                .buttonStyle(DazeButtonStyle(kind: .primary, size: .small))
                                .disabled(!canAct)
                        }
                        Button(action: close) {
                            Label {
                                Text("Close")
                            } icon: {
                                Icon(.close, size: 14).foregroundStyle(.dazeMuted)
                            }
                        }
                        .buttonStyle(.dazeSmallIcon)
                        .help(closeHelp)
                    }
                }
            }
            .font(Theme.Typeface.strong)
            .lineLimit(1)
            .fixedSize()
            .padding(.leading, Theme.Space.l)
            .padding(.trailing, canClose ? Theme.Space.s : Theme.Space.xl)
            .frame(height: Self.height)
        }

        @ViewBuilder private var mark: some View {
            switch stage {
            case .available: Icon(.download).foregroundStyle(.dazeAccent)
            case .ready, .upToDate: Icon(.done).foregroundStyle(.dazeAccent)
            case .failed: Icon(.warning).foregroundStyle(.dazeDanger)
            case .downloading(let fraction): UpdateRing(fraction: fraction)
            case .idle, .checking, .preparing, .installing:
                ProgressView().controlSize(.small).accessibilityHidden(true)
            }
        }

        private var notes: ReleaseNotes? {
            guard stage == .available || stage == .ready, let notes = update?.notes,
                !notes.blocks.isEmpty
            else { return nil }
            return notes
        }

        private var problem: String? {
            if case .failed(let message) = stage { message } else { nil }
        }

        private var canClose: Bool {
            switch stage {
            case .checking, .available, .downloading, .ready, .failed: true
            case .idle, .preparing, .installing, .upToDate: false
            }
        }

        private var closeHelp: LocalizedStringKey {
            switch stage {
            case .checking, .downloading: "Cancel"
            case .available: "Not now"
            case .ready: "Install when Daze quits"
            default: "Close"
            }
        }
    }

    private struct UpdateDetails: View {
        let notes: ReleaseNotes?
        let problem: String?

        var body: some View {
            FittingScroll(maxHeight: 380) {
                Group {
                    if let notes {
                        ReleaseNotesView(notes: notes)
                    } else if let problem {
                        Text(problem)
                            .fixedSize(horizontal: false, vertical: true)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .textSelection(.enabled)
                    }
                }
                .padding(Theme.Card.padding)
            }
            .frame(width: Theme.Card.width)
            .background(.dazeCard)
        }
    }

    private struct UpdateTitleStyle: ButtonStyle {
        func makeBody(configuration: Configuration) -> some View {
            configuration.label
                .padding(.horizontal, Theme.Space.s)
                .frame(height: Theme.Control.smallHeight)
                .hoverPill()
                .focusRing(Pill())
                .pressEffect(configuration.isPressed)
                // Offset horizontal padding so clickable titles align with static text rows.
                .padding(.horizontal, -Theme.Space.s)
        }
    }

    private struct UpdateRing: View {
        let fraction: Double

        var body: some View {
            ZStack {
                Circle().stroke(.dazeInk.opacity(0.14), lineWidth: 2.5)
                Circle()
                    .trim(from: 0, to: max(fraction, 0.02))
                    .stroke(.dazeAccent, style: StrokeStyle(lineWidth: 2.5, lineCap: .round))
                    .rotationEffect(.degrees(-90))
                    .motion(Theme.Motion.slide, value: fraction)
            }
            .padding(1.5)
            .accessibilityHidden(true)
        }
    }

    #if DEBUG
        #Preview("Steps") {
            let update = SampleUpdater.update
            let steps: [(UpdateModel.Stage, String, String?)] = [
                (.checking, "Checking for updates", nil),
                (.available, "Daze 1.1 is available", "Update"),
                (.downloading(0.43), "Downloading update", nil),
                (.preparing, "Preparing update", nil),
                (.ready, "Daze 1.1 is ready", "Relaunch"),
                (.installing, "Relaunching", nil),
                (.upToDate, "Daze is up to date", nil),
                (.failed("Offline"), "Couldn’t update Daze", "Try again"),
            ]
            VStack(alignment: .trailing, spacing: Theme.Space.l) {
                ForEach(steps, id: \.1) { stage, title, action in
                    UpdateCapsule(
                        stage: stage, title: title, update: update,
                        action: action.map { ($0, {}) }, canAct: true, close: {})
                }
            }
            .padding(40)
            .background(.dazeWindow)
            .sampleModel()
        }
    #endif
#endif
