import SwiftUI

// Custom floating overlays (menus, pickers, cards, and dialogs) rendered above window content.
//
// Descendant views publish overlays via `floating`, `sideCard`, `centerCard`, or `question`.
// The nearest ancestor `floatingHost()` (one per window or sheet) renders them in an overlay
// so scroll views never clip them.

nonisolated enum FloatingPlacement: Equatable, Sendable {
    /// Below the anchor view, flipping above when space below is insufficient.
    case beside(HorizontalEdge)
    /// Adjacent to the anchor (trailing, or leading if cramped) without blocking window
    /// interaction.
    case side
    /// Centered over a dimmed backdrop.
    case center

    /// Computes the overlay origin for `size` relative to `anchor`, clamped within `bounds`.
    func origin(of size: CGSize, anchor: CGRect, in bounds: CGRect) -> CGPoint {
        func inside(_ value: CGFloat, _ low: CGFloat, _ high: CGFloat) -> CGFloat {
            max(low, min(value, high))
        }
        let edge: HorizontalEdge
        switch self {
        case .center:
            return CGPoint(x: bounds.midX - size.width / 2, y: bounds.midY - size.height / 2)
        case .side:
            let margin = Theme.Card.margin
            let after = anchor.maxX + Theme.Card.gap
            let before = anchor.minX - Theme.Card.gap - size.width
            let last = bounds.maxX - margin - size.width
            // Fall back to overlapping the trailing edge when neither side has room.
            let x = after <= last ? after : before >= bounds.minX + margin ? before : last
            return CGPoint(
                x: max(bounds.minX + margin, x),
                y: inside(anchor.minY, bounds.minY + margin, bounds.maxY - margin - size.height))
        case .beside(let side): edge = side
        }
        let margin = Theme.Space.m
        let below = anchor.maxY + Theme.Space.s
        let above = anchor.minY - Theme.Space.s - size.height
        let fitsBelow = below + size.height <= bounds.maxY - margin
        let y = fitsBelow || above < bounds.minY + margin ? below : above
        let x = edge == .leading ? anchor.minX : anchor.maxX - size.width
        return CGPoint(
            x: inside(x, bounds.minX + margin, bounds.maxX - margin - size.width),
            y: inside(y, bounds.minY + margin, bounds.maxY - margin - size.height))
    }

    /// Returns the normalized transition origin within `size` (aligned to the anchor view, or
    /// centered for modal overlays).
    func source(anchor: CGRect, in size: CGSize) -> UnitPoint {
        guard size.width > 0, size.height > 0 else { return .center }
        let x: CGFloat
        switch self {
        case .center: return .center
        case .side: x = anchor.midX
        case .beside(let edge): x = edge == .leading ? anchor.minX : anchor.maxX
        }
        return UnitPoint(
            x: min(max(x / size.width, 0), 1), y: min(max(anchor.midY / size.height, 0), 1))
    }
}

private nonisolated struct FloatingItem: Identifiable {
    let id: Namespace.ID
    let anchor: Anchor<CGRect>
    let placement: FloatingPlacement
    let dismiss: () -> Void
    let content: AnyView
}

private nonisolated struct FloatingKey: PreferenceKey {
    static var defaultValue: [FloatingItem] { [] }
    static func reduce(value: inout [FloatingItem], nextValue: () -> [FloatingItem]) {
        value += nextValue()
    }
}

extension View {
    /// Presents a floating menu or picker anchored to this view.
    func floating(
        isPresented: Binding<Bool>, edge: HorizontalEdge = .leading,
        @ViewBuilder content: @escaping () -> some View
    ) -> some View {
        modifier(FloatingModifier(isPresented: isPresented, placement: .beside(edge)) {
            content().floatingCard(cornerRadius: Theme.Radius.panel)
        })
    }

    /// Presents a non-modal card beside this view without blocking window interaction.
    func sideCard(
        isPresented: Binding<Bool>, @ViewBuilder content: @escaping () -> some View
    ) -> some View {
        modifier(FloatingModifier(isPresented: isPresented, placement: .side) {
            content().floatingCard()
        })
    }

    /// Presents a modal card centered over a dimmed backdrop.
    func centerCard(
        isPresented: Binding<Bool>, @ViewBuilder content: @escaping () -> some View
    ) -> some View {
        modifier(FloatingModifier(isPresented: isPresented, placement: .center) {
            content().floatingCard()
        })
    }

    /// Renders floating overlays published by descendant views. Attach once at each window or
    /// sheet root so scroll views don't clip overlays.
    func floatingHost() -> some View {
        // Three nested layers support a card opening a menu that presents a confirmation dialog.
        overlayPreferenceValue(FloatingKey.self) { items in
            FloatingLayer(items: items, level: 1)
                .overlayPreferenceValue(FloatingKey.self) { items in
                    FloatingLayer(items: items, level: 2)
                        .overlayPreferenceValue(FloatingKey.self) {
                            FloatingLayer(items: $0, level: 3)
                        }
                }
        }
        // An outer host must not render the same cards again.
        .transformPreference(FloatingKey.self) { $0 = [] }
    }

    /// Presents a modal confirmation dialog over a dimmed backdrop while `subject` is non-nil.
    /// Use `CommandButton` for dialog actions.
    func question<Subject>(
        _ title: @escaping (Subject) -> Text, presenting subject: Binding<Subject?>,
        @ViewBuilder actions: @escaping (Subject) -> some View,
        message: @escaping (Subject) -> Text? = { _ in nil }
    ) -> some View {
        modifier(
            FloatingModifier(
                isPresented: Binding(get: { subject.wrappedValue != nil }, set: { if !$0 { subject.wrappedValue = nil } }),
                placement: .center
            ) {
                if let shown = subject.wrappedValue {
                    QuestionCard(
                        title: title(shown), message: message(shown),
                        close: { subject.wrappedValue = nil }
                    ) { actions(shown) }
                }
            })
    }

    func question(
        _ title: LocalizedStringKey, isPresented: Binding<Bool>,
        @ViewBuilder actions: @escaping () -> some View, message: @escaping () -> Text? = { nil }
    ) -> some View {
        question(
            { (_: Bool) in Text(title) },
            presenting: Binding(get: { isPresented.wrappedValue ? true : nil }, set: { isPresented.wrappedValue = $0 != nil }),
            actions: { _ in actions() }, message: { _ in message() })
    }
}

private struct FloatingModifier<Card: View>: ViewModifier {
    @Namespace private var id

    @Binding var isPresented: Bool
    let placement: FloatingPlacement
    @ViewBuilder let card: () -> Card

    func body(content: Content) -> some View {
        // Append rather than overwrite so nested floating overlays from `content` are preserved.
        content.transformAnchorPreference(key: FloatingKey.self, value: .bounds) { items, anchor in
            guard isPresented else { return }
            items.append(
                FloatingItem(
                    id: id, anchor: anchor, placement: placement,
                    dismiss: { isPresented = false }, content: AnyView(card())))
        }
    }
}

private struct FloatingLayer: View {
    let items: [FloatingItem]
    let level: Int

    var body: some View {
        GeometryReader { proxy in
            ZStack {
                ForEach(items) { item in
                    Group {
                        if item.placement != .side {
                            // Dismiss backdrop on outside click or tap.
                            Rectangle()
                                .fill(.black.opacity(item.placement == .center ? 0.3 : 0.0001))
                                .ignoresSafeArea()
                                .contentShape(.rect)
                                .onTapGesture(perform: item.dismiss)
                                .blocksSwipes(level: level)
                                .accessibilityHidden(true)
                                .transition(.opacity)
                        }
                        let anchor = proxy[item.anchor]
                        FloatingPlace(anchor: anchor, placement: item.placement) {
                            item.content.blocksSwipes(level: level)
                        }
                        .accessibilityAddTraits(item.placement == .side ? [] : .isModal)
                        .accessibilityAction(.escape, item.dismiss)
                        .transition(
                            .card(from: item.placement.source(anchor: anchor, in: proxy.size)))
                    }
                }
            }
            .animation(Theme.Motion.appear, value: items.map(\.id))
        }
    }
}

/// Positions a floating overlay according to its `FloatingPlacement`.
nonisolated struct FloatingPlace: Layout {
    let anchor: CGRect
    let placement: FloatingPlacement

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        proposal.replacingUnspecifiedDimensions()
    }

    func placeSubviews(
        in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()
    ) {
        let room = ProposedViewSize(
            width: max(0, bounds.width - 2 * Theme.Space.m),
            height: max(0, bounds.height - 2 * Theme.Space.m))
        for subview in subviews {
            let size = subview.sizeThatFits(room)
            let origin = placement.origin(
                of: size, anchor: anchor.offsetBy(dx: bounds.minX, dy: bounds.minY), in: bounds)
            subview.place(at: origin, proposal: ProposedViewSize(size))
        }
    }
}

// MARK: - Questions

private struct QuestionCard<Actions: View>: View {
    @FocusState private var isFocused: Bool

    let title: Text
    let message: Text?
    let close: () -> Void
    @ViewBuilder let actions: Actions

    var body: some View {
        VStack(alignment: .leading, spacing: Theme.Space.m) {
            title
                .font(Theme.Typeface.page)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityAddTraits(.isHeader)
            if let message {
                message
                    .foregroundStyle(.dazeMuted)
                    .fixedSize(horizontal: false, vertical: true)
            }
            VStack(spacing: Theme.Space.s) { actions }
                .buttonStyle(QuestionButtonStyle())
                .environment(\.closeFloating, close)
                .padding(.top, Theme.Space.m)
        }
        .padding(Theme.Editor.padding)
        .frame(maxWidth: 340, alignment: .leading)
        .background(.dazeCard)
        .floatingCard()
        .focusable()
        .focusEffectDisabled()
        .focused($isFocused)
        .onAppear { isFocused = true }
        .onKeyPress(.escape) {
            close()
            return .handled
        }
    }
}

private struct QuestionButtonStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        DazeButtonStyle(
            kind: configuration.role == .cancel ? .quiet : .secondary, fillsWidth: true
        )
        .makeBody(configuration: configuration)
    }
}

// MARK: - Commands

extension EnvironmentValues {
    /// Dismisses the enclosing floating menu or dialog.
    @Entry var closeFloating: (() -> Void)?
}

/// Button for floating menus and dialogs that dismisses the enclosing overlay before running
/// `action` (so `action` can present another overlay). Implemented as a view rather than a
/// `ButtonStyle` because VoiceOver triggers button actions directly, bypassing custom
/// `ButtonStyle` tap handlers.
struct CommandButton<Label: View>: View {
    @Environment(\.closeFloating) private var close

    let role: ButtonRole?
    let action: () -> Void
    let label: Label

    init(role: ButtonRole? = nil, action: @escaping () -> Void, @ViewBuilder label: () -> Label) {
        self.role = role
        self.action = action
        self.label = label()
    }

    var body: some View {
        Button(role: role) {
            close?()
            action()
        } label: {
            label
        }
    }
}

extension CommandButton where Label == Text {
    init(
        _ title: LocalizedStringKey, role: ButtonRole? = nil, action: @escaping () -> Void
    ) {
        self.init(role: role, action: action) { Text(title) }
    }

    @_disfavoredOverload
    init(
        _ title: LocalizedStringResource, role: ButtonRole? = nil, action: @escaping () -> Void
    ) {
        self.init(role: role, action: action) { Text(title) }
    }
}

extension CommandButton where Label == SwiftUI.Label<Text, Icon> {
    init(
        _ title: LocalizedStringKey, icon: DazeIcon, role: ButtonRole? = nil,
        action: @escaping () -> Void
    ) {
        self.init(role: role, action: action) { SwiftUI.Label(title, icon: icon) }
    }
}
