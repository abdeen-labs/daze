#if os(macOS)
    import DazeFFI
    import SwiftUI

    extension View {
        /// Keyboard navigation while a calendar view is focused. Arrows delegate to `onArrow`,
        /// Tab steps through events and reminders, Return opens the selection, Space checks a
        /// reminder off, Delete deletes the selection, and Escape deselects it.
        ///
        /// Return true from `onEscape` to intercept Escape before default handling. `onMove` runs
        /// after keyboard navigation or before opening so the view can scroll the selection into view.
        func calendarKeyboard(
            onEscape: @escaping () -> Bool = { false }, onMove: @escaping () -> Void = {},
            onArrow: @escaping (ArrowDirection) -> Void
        ) -> some View {
            modifier(CalendarKeyboard(onEscape: onEscape, onMove: onMove, onArrow: onArrow))
        }
    }

    private struct CalendarKeyboard: ViewModifier {
        @Environment(AppModel.self) private var model
        @FocusState private var isFocused: Bool

        let onEscape: () -> Bool
        let onMove: () -> Void
        let onArrow: (ArrowDirection) -> Void

        func body(content: Content) -> some View {
            content
                .focusable()
                .focusEffectDisabled()
                .focused($isFocused)
                .defaultFocus($isFocused, true)
                .onAppear { isFocused = true }
                .onChange(of: model.selectedOccurrenceID) { isFocused = true }
                .onChange(of: model.selectedDay) { isFocused = true }
                .onChange(of: model.reminders.selectedID) { isFocused = true }
                .onKeyPress(keys: [.leftArrow, .rightArrow, .upArrow, .downArrow]) { press in
                    guard press.modifiers.isDisjoint(with: [.command, .option, .control, .shift])
                    else { return .ignored }
                    switch press.key {
                    case .leftArrow: onArrow(.left)
                    case .rightArrow: onArrow(.right)
                    case .upArrow: onArrow(.up)
                    default: onArrow(.down)
                    }
                    onMove()
                    return .handled
                }
                .onKeyPress(keys: [.tab, .backTab]) { press in
                    guard
                        model.selectNextOccurrence(
                            backward: press.key == .backTab || press.modifiers.contains(.shift))
                    else { return .ignored }
                    onMove()
                    return .handled
                }
                .onKeyPress(.space) {
                    guard let entry = model.selectedReminder else { return .ignored }
                    model.reminders.toggle(entry.reminder)
                    return .handled
                }
                .onKeyPress(.return) {
                    if let entry = model.selectedReminder {
                        onMove()
                        if model.reminders.openDetail != nil, entry.reminder.canEdit {
                            model.edit(entry.reminder)
                        } else {
                            model.openSelectedReminder()
                        }
                        return .handled
                    }
                    guard let occurrence = model.selectedOccurrence else { return .ignored }
                    onMove()
                    // Second Return opens the editor when details are already open.
                    if model.openDetail != nil, occurrence.canEdit {
                        model.edit(occurrence)
                    } else {
                        model.openSelectedEvent()
                    }
                    return .handled
                }
                .onKeyPress(.escape) {
                    if onEscape() { return .handled }
                    if model.openDetail != nil || model.openDayList != nil
                        || model.openMore != nil || model.reminders.openDetail != nil
                    {
                        model.closePopovers()
                        return .handled
                    }
                    guard model.selectedOccurrenceID != nil || model.reminders.selectedID != nil
                    else { return .ignored }
                    model.selectedOccurrenceID = nil
                    return .handled
                }
                .onDeleteCommand {
                    if let occurrence = model.selectedOccurrence { model.delete(occurrence) }
                    if let entry = model.selectedReminder { model.delete(entry.reminder) }
                }
        }
    }

    extension KeyEquivalent {
        /// ASCII End of Medium (0x19), delivered by macOS for Shift-Tab.
        fileprivate static let backTab = KeyEquivalent("\u{19}")
    }
#endif
