import SwiftUI

/// Handle for programmatically focusing or dismissing a `TimeField`'s number pad.
final class TimePadSession {
    #if os(iOS)
        fileprivate weak var anchor: TimePadAnchor?

        func begin() { _ = anchor?.becomeFirstResponder() }
        func end() { _ = anchor?.resignFirstResponder() }
    #endif
}

#if os(iOS)
    import UIKit

    /// Input action triggered by the on-screen time pad or a hardware keyboard.
    enum TimeKey: Equatable {
        case digit(Int)
        /// Sets the minute component while preserving the current hour.
        case minutes(Int)
        case evening(Bool)
        case delete
        /// Adjusts the time by a signed minute offset.
        case step(Int)
        /// Advances to the next field or dismisses the time pad.
        case finish
    }

    /// Custom numeric input view for entering a time of day on iOS.
    struct TimePad: View {
        @Environment(\.verticalSizeClass) private var height

        let label: LocalizedStringKey
        let context: DateContext
        /// Valid next digits; all other digit keys are disabled.
        let digits: Set<Int>
        /// Current AM/PM state, or nil in 24-hour locales.
        let isEvening: Bool?
        let hasNext: Bool
        let press: (TimeKey) -> Void

        var body: some View {
            VStack(spacing: Theme.Space.s) {
                HStack {
                    Text(label).font(Theme.Typeface.strong).foregroundStyle(.dazeMuted)
                    Spacer()
                    Button(hasNext ? "Next" : "Done") { press(.finish) }.buttonStyle(.dazePrimary)
                }
                .padding(.bottom, 2)
                Grid(horizontalSpacing: Theme.Space.s, verticalSpacing: Theme.Space.s) {
                    ForEach(0..<3) { row in
                        GridRow {
                            ForEach(1..<4) { digit(row * 3 + $0) }
                            minutes(row * 15)
                        }
                    }
                    GridRow {
                        if let isEvening {
                            HStack(spacing: Theme.Space.xs) {
                                half(context.calendar.amSymbol, false, isEvening)
                                half(context.calendar.pmSymbol, true, isEvening)
                            }
                        } else {
                            Color.clear.accessibilityHidden(true)
                        }
                        digit(0)
                        key(.delete) { Icon(.backspace, size: 22) }
                            .buttonRepeatBehavior(.enabled)
                            .accessibilityLabel("Delete")
                        minutes(45)
                    }
                }
                .frame(height: height == .compact ? 164 : 224)
            }
            .padding(.horizontal, Theme.Phone.margin)
            .padding(.vertical, Theme.Space.m)
            .frame(maxWidth: 640)
            .frame(maxWidth: .infinity)
            .dynamicTypeSize(...DynamicTypeSize.xxLarge)
        }

        private func digit(_ digit: Int) -> some View {
            key(.digit(digit)) { Text(digit, format: .number).font(Theme.Typeface.page) }
                .disabled(!digits.contains(digit))
        }

        private func minutes(_ minute: Int) -> some View {
            key(.minutes(minute), isQuiet: true) {
                Text(verbatim: ":" + minute.formatted(.number.precision(.integerLength(2))))
                    .font(Theme.Typeface.section)
            }
            .accessibilityLabel(
                Text(
                    minute == 0
                        ? String(localized: "00 minutes") : String(localized: "\(minute) minutes")))
        }

        private func half(_ symbol: String, _ value: Bool, _ isEvening: Bool) -> some View {
            key(.evening(value), isSelected: value == isEvening) {
                Text(verbatim: symbol).font(Theme.Typeface.strong).minimumScaleFactor(0.5)
            }
            .accessibilityAddTraits(value == isEvening ? .isSelected : [])
        }

        private func key(
            _ key: TimeKey, isQuiet: Bool = false, isSelected: Bool = false,
            @ViewBuilder label: () -> some View
        ) -> some View {
            Button {
                UIDevice.current.playInputClick()
                press(key)
            } label: {
                label().lineLimit(1)
            }
            .buttonStyle(TimeKeyStyle(isQuiet: isQuiet, isSelected: isSelected))
        }
    }

    private struct TimeKeyStyle: ButtonStyle {
        @Environment(\.isEnabled) private var isEnabled

        let isQuiet: Bool
        let isSelected: Bool

        func makeBody(configuration: Configuration) -> some View {
            let shape = RoundedRectangle(cornerRadius: Theme.Radius.field)
            configuration.label
                .foregroundStyle(isSelected ? .dazeOnAccent : isQuiet ? .dazeMuted : .dazeInk)
                .opacity(isEnabled ? 1 : 0.3)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .background(isSelected ? .dazeAccent : .dazeLane, in: shape)
                .overlay { shape.fill(.dazeInk.opacity(configuration.isPressed ? 0.14 : 0)) }
                .contentShape(shape)
        }
    }

    /// UIKit bridge that presents `TimePad` as a custom `inputView` when the time field is tapped.
    struct TimePadHost: UIViewRepresentable {
        let pad: TimePad
        let session: TimePadSession
        let focusChanged: (Bool) -> Void

        func makeUIView(context: Context) -> TimePadAnchor { TimePadAnchor() }

        func updateUIView(_ anchor: TimePadAnchor, context: Context) {
            session.anchor = anchor
            anchor.press = pad.press
            anchor.focusChanged = focusChanged
            let values = context.environment
            anchor.controller.show(
                TimePadRoot(pad: pad, look: values.dazeLook, locale: values.locale),
                isDark: values.colorScheme == .dark)
        }
    }

    /// Propagates theme and locale into the separate input-view window hosting `TimePad`.
    private struct TimePadRoot: View {
        let pad: TimePad
        let look: DazeLook
        let locale: Locale

        var body: some View {
            pad.background(alignment: .top) {
                Rectangle().fill(.dazeLine).frame(height: 1).ignoresSafeArea(edges: .horizontal)
            }
            .background(.dazeWindow, ignoresSafeAreaEdges: .all)
            .environment(\.dazeLook, look)
            .environment(\.locale, locale)
        }
    }

    final class TimePadAnchor: UIView, UIKeyInput {
        fileprivate let controller = TimePadController()
        fileprivate var press: (TimeKey) -> Void = { _ in }
        fileprivate var focusChanged: (Bool) -> Void = { _ in }

        init() {
            super.init(frame: .zero)
            addGestureRecognizer(UITapGestureRecognizer(target: self, action: #selector(tapped)))
        }

        @available(*, unavailable)
        required init?(coder: NSCoder) { fatalError("init(coder:) is not used") }

        override var canBecomeFirstResponder: Bool { true }
        override var inputViewController: UIInputViewController? { controller }

        @objc private func tapped() { becomeFirstResponder() }

        @discardableResult override func becomeFirstResponder() -> Bool {
            let wasFirst = isFirstResponder
            guard super.becomeFirstResponder() else { return false }
            if !wasFirst {
                focusChanged(true)
                scrollIntoView()
            }
            return true
        }

        @discardableResult override func resignFirstResponder() -> Bool {
            let wasFirst = isFirstResponder
            guard super.resignFirstResponder() else { return false }
            if wasFirst { focusChanged(false) }
            return true
        }

        /// Scrolls the enclosing `UIScrollView` to reveal this field (SwiftUI only auto-scrolls
        /// native text fields).
        private func scrollIntoView() {
            Task {
                // Wait for the input view animation and scroll-view inset adjustment to settle.
                try? await Task.sleep(for: .milliseconds(350))
                guard isFirstResponder else { return }
                var view = superview
                while let next = view, !(next is UIScrollView) { view = next.superview }
                guard let scroll = view as? UIScrollView else { return }
                scroll.scrollRectToVisible(
                    convert(bounds, to: scroll).insetBy(dx: 0, dy: -Theme.Space.xl),
                    animated: !Theme.Motion.isReduced)
            }
        }

        // MARK: Hardware keyboard

        var hasText: Bool { true }
        func deleteBackward() { press(.delete) }

        func insertText(_ text: String) {
            for character in text {
                switch character {
                case "\n", "\t": press(.finish)
                case "a", "A": press(.evening(false))
                case "p", "P": press(.evening(true))
                default: if let digit = character.wholeNumberValue { press(.digit(digit)) }
                }
            }
        }

        override var keyCommands: [UIKeyCommand]? {
            [UIKeyCommand.inputUpArrow, UIKeyCommand.inputDownArrow].map {
                UIKeyCommand(input: $0, modifierFlags: [], action: #selector(stepped))
            }
        }

        @objc private func stepped(_ command: UIKeyCommand) {
            press(.step(command.input == UIKeyCommand.inputUpArrow ? 5 : -5))
        }
    }

    private final class TimePadController: UIInputViewController {
        private var host: UIHostingController<TimePadRoot>?

        func show(_ root: TimePadRoot, isDark: Bool) {
            overrideUserInterfaceStyle = isDark ? .dark : .light
            if let host {
                host.rootView = root
                return
            }
            let host = UIHostingController(rootView: root)
            host.sizingOptions = .intrinsicContentSize
            host.view.backgroundColor = .clear
            self.host = host
            if isViewLoaded { install() }
        }

        override func loadView() {
            let pad = PadView(frame: .zero, inputViewStyle: .keyboard)
            pad.allowsSelfSizing = true
            // Required for UIKit to use the input view's intrinsic height instead of the zero
            // initial frame.
            pad.translatesAutoresizingMaskIntoConstraints = false
            inputView = pad
        }

        override func viewDidLoad() {
            super.viewDidLoad()
            install()
        }

        private func install() {
            guard let host, host.parent == nil else { return }
            addChild(host)
            host.view.translatesAutoresizingMaskIntoConstraints = false
            view.addSubview(host.view)
            NSLayoutConstraint.activate([
                host.view.topAnchor.constraint(equalTo: view.topAnchor),
                host.view.bottomAnchor.constraint(equalTo: view.bottomAnchor),
                host.view.leadingAnchor.constraint(equalTo: view.leadingAnchor),
                host.view.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            ])
            host.didMove(toParent: self)
        }

        private final class PadView: UIInputView, UIInputViewAudioFeedback {
            var enableInputClicksWhenVisible: Bool { true }
        }
    }
#endif
