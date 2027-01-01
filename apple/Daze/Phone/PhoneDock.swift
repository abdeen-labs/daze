#if os(iOS)
    import SwiftUI

    /// View switcher and new-event button at the bottom of the screen, or in the header in compact
    /// vertical height.
    struct PhoneDock: View {
        @Environment(AppModel.self) private var model
        @Environment(PhoneCalendar.self) private var phone
        @Namespace private var namespace

        var isInHeader = false

        var body: some View {
            Group {
                if isInHeader {
                    HStack(spacing: Theme.Space.m) {
                        views.frame(width: Theme.Phone.shortDockWidth)
                        newEvent
                    }
                } else {
                    HStack(spacing: Theme.Space.m) {
                        views
                        newEvent
                    }
                    .frame(maxWidth: Theme.Phone.dockWidth)
                    .padding(.horizontal, Theme.Space.xl)
                    .padding(.top, Theme.Phone.dockFade)
                    // Tuck closer to the bottom home indicator.
                    .padding(.bottom, -Theme.Space.m)
                    .frame(maxWidth: .infinity)
                    .background { DockFade() }
                }
            }
            // Cap Dynamic Type so all four tab labels fit without truncation; rely on Large Content
            // Viewer at larger accessibility sizes.
            .dynamicTypeSize(...DynamicTypeSize.xxLarge)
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
                .background(.dazeAccent, in: .circle)
                .contentShape(.circle)
        }

        private var views: some View {
            HStack(spacing: 0) {
                ForEach(PhoneViewMode.allCases) { button(for: $0) }
            }
            .padding(Theme.Space.xs)
            .frame(height: height)
            .background(.dazeAccent, in: Pill())
            .motion(Theme.Motion.slide, value: phone.position.mode)
            .accessibilityElement(children: .contain)
            .accessibilityLabel("View")
            .accessibilityAddTraits(.isTabBar)
        }

        private func button(for mode: PhoneViewMode) -> some View {
            let isSelected = mode == phone.position.mode
            let label = Text(mode.label)
            return Button {
                if isSelected { phone.goToToday() } else { phone.setMode(mode) }
            } label: {
                label
                    .lineLimit(1)
                    .minimumScaleFactor(0.7)
                    .font(Theme.Typeface.text(isInHeader ? 10 : 11, .semibold))
                    .foregroundStyle(isSelected ? .dazeAccent : .dazeOnAccent)
                    .padding(.horizontal, Theme.Space.xxs)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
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
    }

    /// Gradient backdrop behind the floating dock extending into the bottom safe area.
    private struct DockFade: View {
        var body: some View {
            Rectangle()
                .fill(.dazeWindow)
                .mask {
                    VStack(spacing: 0) {
                        LinearGradient(
                            colors: [.clear, .black], startPoint: .top, endPoint: .bottom)
                            .frame(height: Theme.Phone.dockFade)
                        Rectangle()
                    }
                }
                .ignoresSafeArea(edges: [.horizontal, .bottom])
        }
    }

    private struct DockButtonStyle: ButtonStyle {
        func makeBody(configuration: Configuration) -> some View {
            configuration.label
                .opacity(configuration.isPressed ? 0.6 : 1)
                .pressEffect(configuration.isPressed)
        }
    }
#endif
