import DazeFFI
import Foundation

/// Validates an email address using the same rules as the engine.
nonisolated enum EmailAddress {
    /// Returns the trimmed address, or nil if invalid.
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

/// Manages calendar sharing rules with optimistic UI updates rolled back on error.
@Observable
final class SharingModel {
    enum Phase: Equatable {
        case loading, loaded
        case failed(String)
    }

    enum Kind: Hashable { case person, group }

    private(set) var phase = Phase.loading
    private(set) var rules: [SharingRuleView] = []
    /// Rule IDs with an in-flight update.
    private(set) var busy: Set<String> = []
    private(set) var isAdding = false
    /// Error message from the most recent failed action.
    private(set) var failure: String?

    var newAddress = "" { didSet { if newAddress != oldValue { failure = nil } } }
    var newKind = Kind.person
    var newRole = AccessRoleView.reader
    /// Whether Google emails people about access changes.
    var notifies = true

    let calendarID: String
    /// Signed-in user's email; their own access cannot be modified here.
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

    /// Places the user's own rule first, preserving Google's order for the rest.
    private func show(_ rules: [SharingRuleView]) {
        self.rules = rules.filter(isOwn) + rules.filter { !isOwn($0) }
    }

    func isOwn(_ rule: SharingRuleView) -> Bool {
        if case .user(let email) = rule.grantee { EmailAddress.areSame(email, ownAddress) } else { false }
    }

    /// Prevents the user from removing or downgrading their own access.
    func canChange(_ rule: SharingRuleView) -> Bool { !isOwn(rule) }

    /// Roles available for a rule. Public and domain entries are limited to read-only roles unless
    /// another role is already set.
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
            failure = String(localized: "Enter a valid email address, such as name@example.com.")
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
            // Re-sharing with an existing grantee updates their rule.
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

    /// Optimistically applies an edit (or removal when `edit` is nil) while sending the request.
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
