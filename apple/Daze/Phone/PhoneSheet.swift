#if os(iOS)
    import SwiftUI

    /// Standard iOS form sheet with optional Cancel, confirm action, title, and body.
    struct PhoneSheet<Content: View>: View {
        private let title: LocalizedStringKey
        private let confirm: LocalizedStringKey
        private let isWorking: Bool
        private let canConfirm: Bool
        private let cancel: (() -> Void)?
        private let action: () -> Void
        private let content: Content

        /// Omit `cancel` for informational sheets that only have a single close/confirm button.
        init(
            _ title: LocalizedStringKey, confirm: LocalizedStringKey, isWorking: Bool = false,
            canConfirm: Bool = true, cancel: (() -> Void)? = nil, action: @escaping () -> Void,
            @ViewBuilder content: () -> Content
        ) {
            self.title = title
            self.confirm = confirm
            self.isWorking = isWorking
            self.canConfirm = canConfirm
            self.cancel = cancel
            self.action = action
            self.content = content()
        }

        var body: some View {
            VStack(alignment: .leading, spacing: 0) {
                HStack(spacing: Theme.Space.m) {
                    if let cancel {
                        Button("Cancel", icon: .close, role: .cancel, action: cancel)
                            .buttonStyle(DazeButtonStyle(kind: .secondary, isIcon: true))
                    }
                    Spacer(minLength: 0)
                    if isWorking { ProgressView() }
                    Button(confirm, action: action)
                        .buttonStyle(.dazePrimary)
                        .disabled(!canConfirm)
                }
                .padding(.horizontal, Theme.Phone.margin)
                .padding(.top, Theme.Phone.margin)
                Text(title)
                    .font(Theme.Typeface.windowTitle)
                    .accessibilityAddTraits(.isHeader)
                    .padding(.horizontal, Theme.Phone.margin)
                    .padding(.vertical, Theme.Space.l)
                content.frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
            }
            .disabled(isWorking)
            .dazeSheet()
            .interactiveDismissDisabled(isWorking)
        }
    }

    extension View {
        /// Sizes a bottom sheet detent to fit its content height.
        func fitsSheet() -> some View { modifier(FittedSheet()) }
    }

    private struct FittedSheet: ViewModifier {
        @State private var height: CGFloat = 320

        func body(content: Content) -> some View {
            // Allows vertical scrolling when content exceeds available screen height.
            ScrollView {
                content.onGeometryChange(for: CGFloat.self, of: \.size.height) { height = $0 }
            }
            .scrollBounceBehavior(.basedOnSize)
            .fadesScrollEdges()
            .presentationDetents([.height(height)])
            .presentationDragIndicator(.hidden)
        }
    }

    /// Header bar for iOS cards and settings pages with optional back and close buttons.
    struct PhoneTitle: View {
        let title: LocalizedStringKey
        /// Leading back action.
        var back: (() -> Void)? = nil
        /// Trailing dismiss action.
        var close: (() -> Void)? = nil

        var body: some View {
            HStack(spacing: Theme.Space.l) {
                if let back { Button("Back", icon: .left, action: back) }
                Text(title)
                    .font(Theme.Typeface.windowTitle)
                    .lineLimit(2)
                    .minimumScaleFactor(0.8)
                    .accessibilityAddTraits(.isHeader)
                Spacer(minLength: 0)
                if let close { Button("Close", icon: .close, action: close) }
            }
            .buttonStyle(DazeButtonStyle(kind: .secondary, isIcon: true))
            .frame(minHeight: Theme.Control.height)
            .padding(.horizontal, Theme.Phone.margin)
            .padding(.top, Theme.Phone.margin)
        }
    }
#endif
