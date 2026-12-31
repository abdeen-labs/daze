import DazeFFI
import Foundation

/// Editable attachment list and pending input state for the event editor. Attachments are
/// links to already-hosted files; Daze does not upload files.
nonisolated struct AttachmentEdits: Equatable, Sendable {
    struct Item: Identifiable, Equatable, Sendable {
        let id: Int
        var view: AttachmentView

        /// Validated web URL, or nil if the link is not safe to open.
        var url: URL? { WebLink.url(view.url) }

        /// Display title, falling back to the scheme-stripped URL to distinguish untitled files.
        var name: String {
            if let title = view.title, !title.isEmpty { return title }
            return view.url.split(separator: "://", maxSplits: 1).last.map(String.init) ?? view.url
        }
    }

    /// Maximum attachments allowed per event (Google Calendar limit).
    static let most = 25

    static var tooMany: String { String(localized: "An event can have up to \(most) attachments.") }

    private let original: [Item]
    private var nextID: Int
    private(set) var items: [Item]
    private(set) var problem: String?

    var newLink = "" { didSet { if newLink != oldValue { problem = nil } } }
    var newName = "" { didSet { if newName != oldValue { problem = nil } } }

    init(_ attachments: [AttachmentView]) {
        // Assign sequential IDs because multiple attachments can share the same URL.
        original = attachments.enumerated().map { Item(id: $0.offset, view: $0.element) }
        items = original
        nextID = original.count
    }

    /// Full attachment list if modified from the original event, otherwise nil.
    var changed: [AttachmentView]? { items == original ? nil : items.map(\.view) }

    /// True when the pending link or title field contains non-whitespace text.
    var hasTyped: Bool { !Self.trimmed(newLink).isEmpty || !Self.trimmed(newName).isEmpty }

    /// Validates and appends the pending link, returning true on success.
    @discardableResult
    mutating func add() -> Bool {
        guard let link = WebLink.completed(newLink) else {
            problem = String(localized: "Enter a valid URL.")
            return false
        }
        let name = Self.trimmed(newName)
        let title = name.isEmpty ? nil : name
        // Re-adding a previously removed attachment restores it at its original position.
        let removed = original.filter { one in
            !items.contains { $0.id == one.id } && WebLink.areSame(one.view.url, link)
        }
        if removed.isEmpty, items.contains(where: { WebLink.areSame($0.view.url, link) }) {
            problem = String(localized: "This link is already attached.")
            return false
        }
        guard items.count < Self.most else {
            problem = Self.tooMany
            return false
        }
        if var item = removed.first(where: { $0.view.title == title }) ?? removed.first {
            item.view.title = title ?? item.view.title
            items.insert(item, at: items.firstIndex { $0.id > item.id } ?? items.endIndex)
        } else {
            items.append(Item(id: nextID, view: AttachmentView(url: link, title: title)))
            nextID += 1
        }
        newLink = ""
        newName = ""
        return true
    }

    mutating func remove(_ id: Item.ID) {
        items.removeAll { $0.id == id }
        problem = nil
    }

    private static func trimmed(_ text: String) -> String {
        text.trimmingCharacters(in: .whitespacesAndNewlines)
    }
}
