#if os(iOS)
    import SwiftUI

    /// A sideways swipe over a list that only scrolls up and down. Nothing happens, and that
    /// is the point: a button counts any touch that ends on it as a tap, however far the
    /// finger went, unless another gesture took the touch first.
    struct SidewaysSwipe: UIGestureRecognizerRepresentable {
        final class Coordinator: NSObject, UIGestureRecognizerDelegate {
            func gestureRecognizerShouldBegin(_ recognizer: UIGestureRecognizer) -> Bool {
                SidewaysSwipe.isSideways(recognizer)
            }
        }

        static func isSideways(_ recognizer: UIGestureRecognizer) -> Bool {
            guard let pan = recognizer as? UIPanGestureRecognizer else { return false }
            let movement = pan.translation(in: pan.view)
            return abs(movement.x) > abs(movement.y)
        }

        func makeCoordinator(converter: CoordinateSpaceConverter) -> Coordinator {
            Coordinator()
        }

        func makeUIGestureRecognizer(context: Context) -> UIPanGestureRecognizer {
            let recognizer = UIPanGestureRecognizer()
            recognizer.maximumNumberOfTouches = 1
            recognizer.delegate = context.coordinator
            return recognizer
        }
    }
#endif
