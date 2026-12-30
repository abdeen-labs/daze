#if os(macOS)
    import AppKit

    /// Click count of the current mouse event. Used with a single-tap gesture to respond
    /// immediately on the first click without waiting for a double-click timeout.
    var currentClickCount: Int {
        guard let event = NSApp.currentEvent,
            [.leftMouseDown, .leftMouseUp].contains(event.type)
        else { return 1 }
        return event.clickCount
    }
#endif
