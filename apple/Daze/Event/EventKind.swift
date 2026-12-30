import DazeFFI
import Foundation

nonisolated extension EventTypeView {
    var label: LocalizedStringResource {
        switch self {
        case .default: "Event"
        case .focusTime: "Focus time"
        case .outOfOffice: "Out of office"
        case .workingLocation: "Working location"
        case .birthday: "Birthday"
        case .fromGmail: "From Gmail"
        }
    }

    /// The kinds a new event can be. The others only come from Google.
    static let creatable: [EventTypeView] = [.default, .focusTime, .outOfOffice, .workingLocation]

    /// An event with guests, a video call and its own free or busy. The kinds that are about
    /// the person's own time have none of these.
    var isOrdinary: Bool { self == .default || self == .fromGmail }
}

nonisolated extension AutoDeclineView {
    static let all: [AutoDeclineView] = [.nothing, .newConflicts, .allConflicts]

    var label: LocalizedStringResource {
        switch self {
        case .nothing: "Don’t decline anything"
        case .newConflicts: "Decline new invitations"
        case .allConflicts: "Decline new and existing invitations"
        }
    }
}

nonisolated extension VisibilityView {
    var label: LocalizedStringResource {
        switch self {
        case .default: "Calendar’s default"
        case .public: "Public"
        case .private: "Private"
        case .confidential: "Confidential"
        }
    }
}

/// The settings of focus time, time away and working locations, flat for a form.
nonisolated struct KindSettings: Equatable, Sendable {
    enum Place: Hashable, Sendable { case home, office, custom }

    /// Nothing gets declined unless the person asks for it.
    var decline = AutoDeclineView.nothing
    var message = ""
    var doNotDisturb = true
    var place = Place.home
    /// The name of an office or another place.
    var placeName = ""

    init(_ details: TypeDetailsView? = nil) {
        switch details {
        case .focusTime(let decline, let message, let doNotDisturb):
            self.decline = decline
            self.message = message ?? ""
            self.doNotDisturb = doNotDisturb
        case .outOfOffice(let decline, let message):
            self.decline = decline
            self.message = message ?? ""
        case .workingLocation(let place):
            switch place {
            case .home: self.place = .home
            case .office(let label): (self.place, placeName) = (.office, label ?? "")
            case .custom(let label): (self.place, placeName) = (.custom, label ?? "")
            }
        case nil: break
        }
    }

    /// Nil for a kind without settings.
    func details(for kind: EventTypeView) -> TypeDetailsView? {
        func text(_ text: String) -> String? {
            let text = text.trimmingCharacters(in: .whitespacesAndNewlines)
            return text.isEmpty ? nil : text
        }
        let message = text(message)
        switch kind {
        case .focusTime:
            return .focusTime(
                decline: decline, declineMessage: message, doNotDisturb: doNotDisturb)
        case .outOfOffice: return .outOfOffice(decline: decline, declineMessage: message)
        case .workingLocation:
            switch place {
            case .home: return .workingLocation(place: .home)
            case .office: return .workingLocation(place: .office(label: text(placeName)))
            case .custom: return .workingLocation(place: .custom(label: text(placeName)))
            }
        case .default, .birthday, .fromGmail: return nil
        }
    }

    /// In a few words each, for showing them.
    func summary(of kind: EventTypeView) -> [String] {
        switch kind {
        case .focusTime, .outOfOffice:
            var lines = [String(localized: decline.label)]
            if decline != .nothing, !message.isEmpty { lines.append("“\(message)”") }
            if kind == .focusTime, doNotDisturb { lines.append(String(localized: "Do not disturb")) }
            return lines
        case .workingLocation:
            if place != .home, !placeName.isEmpty { return [placeName] }
            switch place {
            case .home: return [String(localized: "Home")]
            case .office: return [String(localized: "Office")]
            case .custom: return [String(localized: "Another place")]
            }
        case .default, .birthday, .fromGmail: return []
        }
    }
}

/// A file on an event. Only a web address can be opened.
nonisolated struct AttachmentLink: Identifiable, Equatable, Sendable {
    let url: URL
    let name: String
    var id: URL { url }

    /// Each address once.
    static func links(to attachments: [AttachmentView]) -> [AttachmentLink] {
        var seen = Set<URL>()
        return attachments.compactMap { attachment in
            guard let url = WebLink.url(attachment.url), seen.insert(url).inserted else {
                return nil
            }
            let title = attachment.title ?? ""
            return AttachmentLink(url: url, name: title.isEmpty ? WebLink.displayName(url) : title)
        }
    }
}
