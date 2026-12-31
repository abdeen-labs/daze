#if os(macOS)
    import SwiftUI

    /// Pinching on a trackpad moves between the month, a week, and a day.
    nonisolated enum Pinch {
        /// The scale of the fingers' movement that changes the view.
        static let open: CGFloat = 1.3
        static let close: CGFloat = 0.75

        /// Whether the pinch changes the view: true for fewer days, and false for more.
        static func zoomsIn(at magnification: CGFloat) -> Bool? {
            magnification >= open ? true : magnification <= close ? false : nil
        }

        /// How much to scale the calendar while the fingers move, as a hint of what comes.
        static func scale(at magnification: CGFloat) -> CGFloat {
            1 + (min(max(magnification, close), open) - 1) * 0.2
        }
    }

    extension View {
        /// `day` returns the day at a point in this view.
        func pinchesToZoom(day: @escaping (CGPoint) -> Day) -> some View {
            modifier(PinchToZoom(day: day))
        }
    }

    private struct PinchToZoom: ViewModifier {
        @Environment(AppModel.self) private var model
        /// Whether this pinch changed the view already. One pinch moves one step.
        @State private var isDone = false
        /// Goes back to false when the system cancels a pinch too, which doesn't count as an end.
        @GestureState private var isPinching = false

        let day: (CGPoint) -> Day

        func body(content: Content) -> some View {
            content.simultaneousGesture(
                MagnifyGesture(minimumScaleDelta: 0.02)
                    .updating($isPinching) { _, isPinching, _ in isPinching = true }
                    .onChanged { value in
                        guard !isDone, !model.isShowingEdit else { return }
                        let isZoomingIn = value.magnification > 1
                        guard (isZoomingIn ? model.viewMode.closer : model.viewMode.wider) != nil
                        else { return model.pinch = 1 }
                        guard let zoomsIn = Pinch.zoomsIn(at: value.magnification) else {
                            model.pinch = Pinch.scale(at: value.magnification)
                            return
                        }
                        isDone = true
                        NSHapticFeedbackManager.defaultPerformer.perform(
                            .levelChange, performanceTime: .now)
                        Theme.Motion.run(Theme.Motion.page) {
                            model.pinch = 1
                            model.zoom(in: zoomsIn, at: day(value.startLocation))
                        }
                    }
            )
            .onChange(of: isPinching) {
                guard !isPinching else { return }
                isDone = false
                Theme.Motion.run { model.pinch = 1 }
            }
        }
    }

    /// Scales the calendar during a pinch. Kept apart so that only this redraws.
    struct PinchScale: ViewModifier {
        @Environment(AppModel.self) private var model
        @Environment(\.accessibilityReduceMotion) private var reduceMotion

        func body(content: Content) -> some View {
            content.scaleEffect(reduceMotion ? 1 : model.pinch)
        }
    }
#endif
