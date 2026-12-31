#if os(macOS)
    import SwiftUI

    /// Thresholds and live scale calculation for trackpad pinch-to-zoom across month, week, and
    /// day views.
    nonisolated enum Pinch {
        /// Magnification thresholds that trigger switching to a narrower (`open`) or wider (`close`) view.
        static let open: CGFloat = 1.3
        static let close: CGFloat = 0.75

        /// Returns true to zoom in (fewer days), false to zoom out (more days), or nil below threshold.
        static func zoomsIn(at magnification: CGFloat) -> Bool? {
            magnification >= open ? true : magnification <= close ? false : nil
        }

        /// Damped preview scale factor applied while a pinch gesture is in progress.
        static func scale(at magnification: CGFloat) -> CGFloat {
            1 + (min(max(magnification, close), open) - 1) * 0.2
        }
    }

    extension View {
        /// Adds trackpad pinch-to-zoom; `day` maps a view-local point to the anchor day.
        func pinchesToZoom(day: @escaping (CGPoint) -> Day) -> some View {
            modifier(PinchToZoom(day: day))
        }
    }

    private struct PinchToZoom: ViewModifier {
        @Environment(AppModel.self) private var model
        /// Ensures each pinch gesture triggers at most one view-mode step.
        @State private var isDone = false
        /// Tracks active pinch state via `@GestureState`, which resets even when the system
        /// cancels the gesture without invoking `.onEnded`.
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

    /// Applies live pinch scaling in an isolated modifier so gesture updates do not invalidate
    /// sibling views. Disabled when Reduce Motion is enabled.
    struct PinchScale: ViewModifier {
        @Environment(AppModel.self) private var model
        @Environment(\.accessibilityReduceMotion) private var reduceMotion

        func body(content: Content) -> some View {
            content.scaleEffect(reduceMotion ? 1 : model.pinch)
        }
    }
#endif
