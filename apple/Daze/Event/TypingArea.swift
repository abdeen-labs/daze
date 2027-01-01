import SwiftUI

extension View {
    /// Counts taps here as taps on the text field inside, so they leave the keyboard open.
    @ViewBuilder func typingArea() -> some View {
        #if os(iOS)
            background(TypingArea())
        #else
            self
        #endif
    }
}

#if os(iOS)
    import UIKit

    extension View {
        /// Closes the keyboard or time pad when the form is dragged or tapped outside a field.
        /// Controls still get the tap.
        func closesKeyboard() -> some View {
            scrollDismissesKeyboard(.immediately)
                .gesture(TapOutsideFields())
        }

        /// Fades a form's edges, and keeps the line being typed above the fade at the keyboard.
        func fadesFormEdges() -> some View {
            // Unlike padding, an inset adds to the keyboard's height.
            fadesScrollEdges().safeAreaInset(edge: .bottom, spacing: 0) {
                Color.clear.frame(height: EdgeFade.length).allowsHitTesting(false)
            }
        }
    }

    private struct TypingArea: UIViewRepresentable {
        final class Area: UIView {}

        func makeUIView(context: Context) -> Area {
            let area = Area()
            area.isUserInteractionEnabled = false
            return area
        }

        func updateUIView(_ area: Area, context: Context) {}
    }

    private struct TapOutsideFields: UIGestureRecognizerRepresentable {
        final class Coordinator: NSObject, UIGestureRecognizerDelegate {
            func gestureRecognizer(
                _ recognizer: UIGestureRecognizer, shouldReceive touch: UITouch
            ) -> Bool {
                guard let view = recognizer.view else { return false }
                return !Self.hasField(at: touch, in: view)
            }

            func gestureRecognizer(
                _ recognizer: UIGestureRecognizer,
                shouldRecognizeSimultaneouslyWith other: UIGestureRecognizer
            ) -> Bool { true }

            private static func hasField(at touch: UITouch, in view: UIView) -> Bool {
                let isField =
                    view is UITextField || view is UITextView || view is TimePadAnchor
                    || view is TypingArea.Area
                if isField, view.bounds.contains(touch.location(in: view)) { return true }
                return view.subviews.contains { hasField(at: touch, in: $0) }
            }
        }

        func makeCoordinator(converter: CoordinateSpaceConverter) -> Coordinator { Coordinator() }

        func makeUIGestureRecognizer(context: Context) -> UITapGestureRecognizer {
            let recognizer = UITapGestureRecognizer()
            recognizer.cancelsTouchesInView = false
            recognizer.delegate = context.coordinator
            return recognizer
        }

        func handleUIGestureRecognizerAction(_ recognizer: UITapGestureRecognizer, context: Context) {
            endTyping()
        }
    }
#endif
