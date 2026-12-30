import DazeFFI
import Foundation

/// An email address someone typed, checked the way the engine will.
nonisolated enum EmailAddress {
    /// The address without the spaces around it, or nil when it can't be one.
    static func checked(_ text: String) -> String? {
        let text = text.trimmingCharacters(in: .whitespacesAndNewlines)
        let parts = text.split(separator: "@", omittingEmptySubsequences: false)
        guard parts.count == 2, !parts[0].isEmpty, parts[1].contains("."),
            !parts[1].hasPrefix("."), !parts[1].hasSuffix("."),
            !text.contains(where: { $0.isWhitespace || $0 == "," || $0 == ";" })
        else { return nil }
        return text
    }

    static func areSame(_ a: String?, _ b: String?) -> Bool {
        guard let a, let b else { return false }
        return a.caseInsensitiveCompare(b) == .orderedSame
    }
}

/// Who a calendar is shared with. Every change needs Google's answer, so it is shown at once
/// and taken back if Google refuses.
@Observable
final class SharingModel {
    enum Phase: Equatable {
        case loading, loaded
        case failed(String)
    }

    enum Kind: Hashable { case person, group }

    private(set) var phase = Phase.loading
    private(set) var rules: [SharingRuleView] = []
    /// Rules with a change on its way.
    private(set) var busy: Set<String> = []
    private(set) var isAdding = false
    /// Why the last change didn't work.
    private(set) var failure: String?

    var newAddress = "" { didSet { if newAddress != oldValue { failure = nil } } }
    var newKind = Kind.person
    var newRole = AccessRoleView.reader
    /// Whether Google emails people about their access.
    var notifies = true

    let calendarID: String
    /// The signed-in person, whose own access can't be changed here.
    private let ownAddress: String?
    @ObservationIgnored private let engine: EngineClient

    init(calendarID: String, ownAddress: String?, engine: EngineClient) {
        self.calendarID = calendarID
        self.ownAddress = ownAddress
        self.engine = engine
    }

    func load() async {
        phase = .loading
        let id = calendarID
        do {
            show(try await engine.runAsync { try await $0.sharingRules(calendarId: id) })
            phase = .loaded
        } catch {
            phase = .failed(UserNotice(error, during: .loadSharing).message)
        }
    }

    /// The person themselves first, then as Google lists them.
    private func show(_ rules: [SharingRuleView]) {
        self.rules = rules.filter(isOwn) + rules.filter { !isOwn($0) }
    }

    func isOwn(_ rule: SharingRuleView) -> Bool {
        if case .user(let email) = rule.grantee { EmailAddress.areSame(email, ownAddress) } else { false }
    }

    /// Taking away one's own access would lock the person out of this very list.
    func canChange(_ rule: SharingRuleView) -> Bool { !isOwn(rule) }

    /// The roles to offer. The public and whole organizations only get to look, but a role
    /// they were given elsewhere stays among the choices.
    static func roles(for rule: SharingRuleView) -> [AccessRoleView] {
        switch rule.grantee {
        case .user, .group: return allRoles
        case .everyone, .domain:
            return allRoles.filter { [.freeBusy, .reader, rule.role].contains($0) }
        }
    }

    static let allRoles: [AccessRoleView] = [
        .freeBusy, .reader, .writerWithoutPrivate, .writer, .owner,
    ]

    var canAdd: Bool {
        !isAdding && !newAddress.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    func add() async {
        guard canAdd else { return }
        guard let address = EmailAddress.checked(newAddress) else {
            failure = String(localized: "Enter a full email address, such as name@example.com.")
            return
        }
        failure = nil
        isAdding = true
        defer { isAdding = false }
        let grantee: GranteeView = newKind == .person ? .user(email: address) : .group(email: address)
        let (id, role, notifies) = (calendarID, newRole, notifies)
        do {
            let rule = try await engine.runAsync {
                try await $0.shareCalendar(
                    calendarId: id, grantee: grantee, role: role, notify: notifies)
            }
            // Sharing with someone again changes the access they have.
            show(rules.filter { $0.id != rule.id } + [rule])
            newAddress = ""
        } catch {
            failure = UserNotice(error, during: .changeSharing).message
        }
    }

    func setRole(_ role: AccessRoleView, of rule: SharingRuleView) async {
        guard canChange(rule), role != rule.role else { return }
        let (id, notifies) = (calendarID, notifies)
        await change(rule, { $0.role = role }) {
            _ = try await $0.changeSharingRule(
                calendarId: id, ruleId: rule.id, role: role, notify: notifies)
        }
    }

    func remove(_ rule: SharingRuleView) async {
        guard canChange(rule) else { return }
        let id = calendarID
        await change(rule, nil) { try await $0.removeSharingRule(calendarId: id, ruleId: rule.id) }
    }

    /// Shows a change to a rule, or its removal without `edit`, while it is sent.
    private func change(
        _ rule: SharingRuleView, _ edit: ((inout SharingRuleView) -> Void)?,
        _ send: @escaping @Sendable (EngineClient.Engine) async throws -> Void
    ) async {
        guard let index = rules.firstIndex(where: { $0.id == rule.id }),
            busy.insert(rule.id).inserted
        else { return }
        failure = nil
        if let edit { edit(&rules[index]) } else { rules.remove(at: index) }
        do {
            try await engine.runAsync(send)
        } catch {
            if let index = rules.firstIndex(where: { $0.id == rule.id }) {
                rules[index] = rule
            } else {
                rules.insert(rule, at: min(index, rules.count))
            }
            failure = UserNotice(error, during: .changeSharing).message
        }
        busy.remove(rule.id)
    }
}
