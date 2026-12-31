import DazeFFI
import Foundation

/// The attachments of the event in the editor, and the one being typed. An attachment is a link
/// to a file that is already online: Daze uploads nothing.
nonisolated struct AttachmentEdits: Equatable, Sendable {
    struct Item: Identifiable, Equatable, Sendable {
        let id: Int
        var view: AttachmentView

        /// Nil when the link isn't safe to open.
        var url: URL? { WebLink.url(view.url) }

        /// Its title, or the link without its scheme, which tells untitled files apart.
        var name: String {
            if let title = view.title, !title.isEmpty { return title }
            return view.url.split(separator: "://", maxSplits: 1).last.map(String.init) ?? view.url
        }
    }

    /// Google's limit for one event.
    static let most = 25

    static var tooMany: String { String(localized: "An event can have up to \(most) attachments.") }

    private let original: [Item]
    private var nextID: Int
    private(set) var items: [Item]
    private(set) var problem: String?

    var newLink = "" { didSet { if newLink != oldValue { problem = nil } } }
    var newName = "" { didSet { if newName != oldValue { problem = nil } } }

    init(_ attachments: [AttachmentView]) {
        // Two attachments can have the same link, so links don't identify them.
        original = attachments.enumerated().map { Item(id: $0.offset, view: $0.element) }
        items = original
        nextID = original.count
    }

    /// The whole list when it differs from the event's, otherwise nil.
    var changed: [AttachmentView]? { items == original ? nil : items.map(\.view) }

    /// Something was typed that isn't in the list yet.
    var hasTyped: Bool { !Self.trimmed(newLink).isEmpty || !Self.trimmed(newName).isEmpty }

    /// Attaches the typed link. Returns whether it could.
    @discardableResult
    mutating func add() -> Bool {
        guard let link = WebLink.completed(newLink) else {
            problem = String(localized: "Enter a valid URL.")
            return false
        }
        let name = Self.trimmed(newName)
        let title = name.isEmpty ? nil : name
        // One that was removed a moment ago comes back in its old place.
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
