#if os(iOS)
    import SwiftUI

    /// Floating bottom view switcher and new-event button (embedded in the header in compact
    /// vertical height).
    struct PhoneDock: View {
        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone
        @Environment(\.accessibilityReduceMotion) private var reduceMotion
        @Namespace private var namespace

        var isInHeader = false

        var body: some View {
            Group {
                if isInHeader {
                    HStack(spacing: Theme.Space.m) {
                        today.fixedSize()
                        views.frame(width: Theme.Phone.shortDockWidth)
                        newEvent
                    }
                } else {
                    HStack(spacing: 2 * Theme.Phone.dockRing) {
                        views
                        newEvent
                    }
                    .frame(maxWidth: Theme.Phone.dockWidth)
                    .padding(.horizontal, Theme.Space.xl)
                    .padding(.top, Theme.Space.m)
                    // Tuck closer to the bottom home indicator.
                    .padding(.bottom, -Theme.Space.m)
                    .frame(maxWidth: .infinity)
                    .overlay(alignment: .top) {
                        today.offset(y: -Theme.Control.smallHeight - Theme.Space.xs)
                    }
                }
            }
            // Cap Dynamic Type size and rely on Large Content Viewer for accessibility scaling.
            .dynamicTypeSize(...DynamicTypeSize.xLarge)
            .sensoryFeedback(.selection, trigger: phone.position.mode)
        }

        private var height: CGFloat { isInHeader ? Theme.Phone.shortDock : Theme.Phone.dock }

        /// New-item button: creates an event directly, or opens an event/reminder menu when
        /// Reminders is connected.
        @ViewBuilder private var newEvent: some View {
            if model.reminders.isConnected {
                ActionMenu(style: DockButtonStyle()) {
                    plus
                } rows: {
                    CommandButton("New event", icon: .calendar) { phone.createEvent() }
                    CommandButton("New reminder", icon: .done) { phone.createReminder() }
                }
                .disabled(model.phase != .ready)
                .accessibilityLabel("New")
                .accessibilityShowsLargeContentViewer { Label("New", icon: .plus) }
            } else {
                Button {
                    phone.createEvent()
                } label: {
                    plus
                }
                .buttonStyle(DockButtonStyle())
                .disabled(model.phase != .ready)
                .accessibilityLabel("New event")
                .accessibilityShowsLargeContentViewer { Label("New event", icon: .plus) }
            }
        }

        private var plus: some View {
            Icon(.plus, size: isInHeader ? 20 : 24)
                .foregroundStyle(.dazeOnAccent)
                .frame(width: height, height: height)
                .background { DockBackground() }
                .contentShape(.circle)
        }

        private var views: some View {
            HStack(spacing: 0) {
                ForEach(PhoneViewMode.allCases) { button(for: $0) }
            }
            .padding(isInHeader ? Theme.Space.xs : Theme.Space.s)
            .frame(height: height)
            .background { DockBackground() }
            .animation(reduceMotion ? nil : Theme.Motion.slide, value: phone.position.mode)
            .accessibilityElement(children: .contain)
            .accessibilityLabel("View")
            .accessibilityAddTraits(.isTabBar)
        }

        private func button(for mode: PhoneViewMode) -> some View {
            let isSelected = mode == phone.position.mode
            let label = Text(mode.label(isWide: phone.position.isWide))
            return Button {
                if isSelected { phone.goToToday() } else { phone.setMode(mode) }
            } label: {
                HStack(spacing: Theme.Space.s) {
                    Icon(mode.icon, size: 20)
                    if isSelected { label.lineLimit(1).fixedSize() }
                }
                .font(Theme.Typeface.text(11, .semibold))
                .foregroundStyle(isSelected ? .dazeAccent : .dazeOnAccent)
                .opacity(isSelected ? 1 : 0.85)
                .padding(.horizontal, isSelected ? 19 : 0)
                .frame(maxWidth: isSelected ? nil : .infinity, maxHeight: .infinity)
                .background {
                    if isSelected {
                        Pill().fill(.dazeOnAccent)
                            .matchedGeometryEffect(id: "selection", in: namespace)
                    }
                }
                .contentShape(Pill())
            }
            .buttonStyle(DockButtonStyle())
            .accessibilityLabel(label)
            .accessibilityHint(isSelected ? Text("Goes to today") : Text(verbatim: ""))
            .accessibilityAddTraits(isSelected ? .isSelected : [])
            .accessibilityShowsLargeContentViewer {
                Icon(mode.icon)
                label
            }
        }

        /// Floating "Today" pill shown when today is outside the visible page.
        @ViewBuilder private var today: some View {
            let clock = model.clock
            let isAway = !phone.position.page(in: clock.context).contains(clock.today)
            ZStack {
                if isAway {
                    Button("Today") { phone.goToToday() }
                        .buttonStyle(.dazeSmall)
                        .background { Pill().inset(by: -Theme.Phone.dockRing).fill(.dazeWindow) }
                        .transition(reduceMotion ? .opacity : .opacity.combined(with: .offset(y: 12)))
                }
            }
            .animation(Theme.Motion.slide, value: isAway)
        }
    }

    /// Accent-filled pill with a window-colored outer halo.
    private struct DockBackground: View {
        var body: some View {
            Pill().inset(by: -Theme.Phone.dockRing).fill(.dazeWindow)
            Pill().fill(.dazeAccent)
        }
    }

    private struct DockButtonStyle: ButtonStyle {
        func makeBody(configuration: Configuration) -> some View {
            configuration.label.opacity(configuration.isPressed ? 0.6 : 1)
        }
    }
#endif
