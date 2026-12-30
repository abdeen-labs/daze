#if os(macOS)
    import AppKit

    /// How many clicks the mouse event being handled stands for. A single tap gesture plus
    /// this responds to the first click at once; pairing single and double tap gestures
    /// would hold every click back until a second one is ruled out.
    var currentClickCount: Int {
        guard let event = NSApp.currentEvent,
            [.leftMouseDown, .leftMouseUp].contains(event.type)
        else { return 1 }
        return event.clickCount
    }
#endif
