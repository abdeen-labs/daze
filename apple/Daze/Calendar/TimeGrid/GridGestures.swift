import DazeFFI
import SwiftUI

extension CoordinateSpaceProtocol where Self == NamedCoordinateSpace {
    /// The day columns of the time grid, which scroll.
    static var timeGrid: Self { .named("timeGrid") }
    /// The day columns of the all-day section.
    static var allDaySection: Self { .named("allDaySection") }
}

#if os(macOS)
    /// Reports a drag to the session. Nothing is worked out here.
    private struct GridDrag: ViewModifier {
        enum Target {
            case time(TimeDrag.Kind, OccurrenceView?)
            case days(OccurrenceView)
        }

        @Environment(AppModel.self) private var model
        @Environment(GridDragSession.self) private var session
        @GestureState private var isActive = false

        let target: Target
        let isEnabled: Bool

        func body(content: Content) -> some View {
            content
                .gesture(gesture, isEnabled: isEnabled)
                .onChange(of: isActive) { _, isActive in
                    guard !isActive else { return }
                    // `onEnded` normally got there first; this is for when it never runs.
                    let gesture = session.gestureCount
                    Task {
                        try? await Task.sleep(for: .milliseconds(100))
                        session.gestureStopped(gesture)
                    }
                }
        }

        private var gesture: some Gesture {
            DragGesture(minimumDistance: 4, coordinateSpace: space)
                .updating($isActive) { _, isActive, _ in isActive = true }
                .onChanged { value in
                    switch target {
                    case .time(let kind, let occurrence):
                        session.update(
                            kind, occurrence, from: value.startLocation, to: value.location,
                            in: model)
                    case .days(let occurrence):
                        session.updateDays(
                            occurrence, from: value.startLocation, to: value.location, in: model)
                    }
                }
                .onEnded { _ in session.end(in: model) }
        }

        private var space: NamedCoordinateSpace {
            switch target {
            case .time: .timeGrid
            case .days: .allDaySection
            }
        }
    }

    extension View {
        /// Dragging this view creates, moves, or resizes in the time grid.
        func dragsTime(
            _ kind: TimeDrag.Kind, of occurrence: OccurrenceView? = nil, isEnabled: Bool = true
        ) -> some View {
            modifier(GridDrag(target: .time(kind, occurrence), isEnabled: isEnabled))
        }

        /// Dragging this view moves the event by whole days.
        func dragsDays(of occurrence: OccurrenceView) -> some View {
            modifier(GridDrag(target: .days(occurrence), isEnabled: occurrence.canEdit))
        }
    }
#endif
