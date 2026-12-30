#if os(iOS)
    import SwiftUI

    /// A sheet that asks for something: Cancel, the button that does it, and a title below them.
    struct PhoneSheet<Content: View>: View {
        private let title: LocalizedStringKey
        private let confirm: LocalizedStringKey
        private let isWorking: Bool
        private let canConfirm: Bool
        private let cancel: (() -> Void)?
        private let action: () -> Void
        private let content: Content

        /// Without `cancel` there is nothing to take back, only the button that closes it.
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
        /// Makes a sheet as tall as what is in it, over the bottom of the screen.
        func fitsSheet() -> some View { modifier(FittedSheet()) }
    }

    private struct FittedSheet: ViewModifier {
        @State private var height: CGFloat = 320

        func body(content: Content) -> some View {
            // Scrolls where the screen is too short for it.
            ScrollView {
                content.onGeometryChange(for: CGFloat.self, of: \.size.height) { height = $0 }
            }
            .scrollBounceBehavior(.basedOnSize)
            .presentationDetents([.height(height)])
            .presentationDragIndicator(.hidden)
        }
    }

    /// The title at the top of a card or page, with a round button to leave it.
    struct PhoneTitle: View {
        let title: LocalizedStringKey
        /// Goes back a page, on the left.
        var back: (() -> Void)? = nil
        /// Closes everything, on the right.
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
