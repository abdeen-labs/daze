import DazeFFI
import Foundation

/// Validates calendar subscription URLs client-side before sending them to the engine.
nonisolated enum LinkAddress {
    enum Problem: Equatable, Sendable {
        case empty, unsupportedScheme, noSite, containsPassword

        var message: LocalizedStringResource {
            switch self {
            case .empty: "Enter a calendar URL."
            case .unsupportedScheme: "URL must start with https:// or webcal://."
            case .noSite: "Incomplete calendar URL."
            case .containsPassword: "URLs with a username or password aren’t supported."
            }
        }
    }

    static func problem(with text: String) -> Problem? {
        let text = trimmed(text)
        guard !text.isEmpty else { return .empty }
        guard let separator = text.range(of: "://"),
            ["https", "http", "webcal", "webcals"].contains(
                text[..<separator.lowerBound].lowercased())
        else { return .unsupportedScheme }
        // The scheme doesn't matter to the parser, but an unusual one can change its rules.
        guard let parts = URLComponents(string: "https://" + text[separator.upperBound...]),
            let host = parts.host, !host.isEmpty
        else { return .noSite }
        return parts.user != nil || parts.password != nil ? .containsPassword : nil
    }

    static func trimmed(_ text: String) -> String {
        text.trimmingCharacters(in: .whitespacesAndNewlines)
    }
}

/// The sheet that adds a calendar.
@Observable
final class AddCalendarModel {
    enum Kind: Hashable { case local, iCloud, link }

    var kind: Kind { didSet { failure = nil } }
    var name = ""
    var color: String
    /// The link's address as typed. It can hold a private token, so it is only ever here: it
    /// is cleared when the calendar is added or the sheet closes, and never logged.
    var address = "" { didSet { if address != oldValue { failure = nil } } }
    /// Whether there is an iCloud account to add a calendar to.
    let offersICloud: Bool
    private(set) var isWorking = false
    /// What to show next to the field that needs attention.
    private(set) var failure: String?

    @ObservationIgnored private let engine: EngineClient
    @ObservationIgnored private var attempt = 0

    init(
        engine: EngineClient, usedColors: [String] = [], offersICloud: Bool = false,
        kind: Kind = .local
    ) {
        self.engine = engine
        self.kind = kind
        self.offersICloud = offersICloud
        color = CalendarColor.unused(among: usedColors).hex
    }

    /// Whether there is enough to try. An address that can't work is explained on trying.
    var canSubmit: Bool {
        guard !isWorking else { return false }
        return kind == .link ? !LinkAddress.trimmed(address).isEmpty : !trimmedName.isEmpty
    }

    private var trimmedName: String {
        name.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    /// Adds the calendar. Returns its ID, or nil when it failed or was canceled.
    func submit() async -> String? {
        guard canSubmit else { return nil }
        failure = nil
        if kind == .link, let problem = LinkAddress.problem(with: address) {
            failure = String(localized: problem.message)
            return nil
        }
        attempt += 1
        let current = attempt
        isWorking = true
        do {
            let id = try await kind == .link ? subscribe() : create(inICloud: kind == .iCloud)
            guard current == attempt else {
                // Canceled after the engine had already finished; remove the created calendar.
                _ = try? await engine.run { try $0.deleteCalendar(calendarId: id) }
                return nil
            }
            isWorking = false
            address = ""
            return id
        } catch {
            guard current == attempt else { return nil }
            isWorking = false
            failure =
                kind == .link
                ? LinkFailure.message(for: error, during: .subscribe)
                : UserNotice(error, during: .changeCalendar).message
            return nil
        }
    }

    /// Cancels the in-flight request and clears the address. If the engine still finishes
    /// creating the calendar, `submit()` deletes it.
    func cancel() {
        attempt += 1
        isWorking = false
        address = ""
        failure = nil
    }

    private func create(inICloud: Bool) async throws -> String {
        let (name, color) = (trimmedName, color)
        return try await engine.run { engine in
            let calendar =
                inICloud
                ? try engine.createIcloudCalendar(name: name, color: color)
                : try engine.createLocalCalendar(name: name, color: color)
            return calendar.id
        }
    }

    private func subscribe() async throws -> String {
        let (url, color) = (LinkAddress.trimmed(address), color)
        let name = trimmedName.isEmpty ? nil : trimmedName
        return try await engine.runAsync {
            try await $0.subscribeLinkCalendar(url: url, name: name, color: color).id
        }
    }
}
