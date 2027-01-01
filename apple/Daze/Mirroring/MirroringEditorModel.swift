import DazeFFI
import Foundation

/// Draft state for creating or editing a mirroring rule.
@Observable
final class MirroringEditorModel: Identifiable {
    /// Validation error preventing the rule from being saved.
    enum Problem: Equatable {
        case noCalendars, taken, longName, longTitle

        var message: LocalizedStringResource {
            switch self {
            case .noCalendars: "Select both source and destination calendars."
            case .taken: "Another rule already copies between these calendars."
            case .longName: "The name can’t be longer than 100 characters."
            case .longTitle: "The title can’t be longer than 200 characters."
            }
        }
    }

    /// Existing rule being edited, or nil when creating a new rule. Source and destination
    /// calendars are immutable after creation.
    let rule: MirroringRuleView?
    var name: String
    var enabled: Bool
    /// Whether this rule syncs across other devices signed in to the same account.
    var synced: Bool
    var sourceID: String? {
        didSet { if destinationID == sourceID { destinationID = nil } }
    }
    var destinationID: String?
    /// Rule options excluding `title`, which is edited via `usesOriginalTitle` and `titleText`.
    var options: MirroringOptionsView
    var usesOriginalTitle: Bool
    var titleText: String
    private(set) var isSaving = false
    /// Error from the last save attempt.
    private(set) var failure: UserNotice?

    @ObservationIgnored private let others: [MirroringRuleView]
    @ObservationIgnored private let engine: EngineClient

    /// Initializes editor state for an existing `rule` or a new rule when nil. `others` contains
    /// all other rules for duplicate-pair validation.
    init(_ rule: MirroringRuleView?, others: [MirroringRuleView], engine: EngineClient) {
        self.rule = rule
        self.others = others
        self.engine = engine
        name = rule?.name ?? ""
        enabled = rule?.enabled ?? true
        synced = rule?.synced ?? true
        sourceID = rule?.source.id
        destinationID = rule?.destination.id
        let options = rule?.options ?? defaultMirroringOptions()
        self.options = options
        switch options.title {
        case .original:
            (usesOriginalTitle, titleText) = (true, "")
        case .text(let text):
            (usesOriginalTitle, titleText) = (false, text)
        }
    }

    var isNew: Bool { rule == nil }

    var problem: Problem? {
        if isNew {
            guard let sourceID, let destinationID else { return .noCalendars }
            if others.contains(where: {
                $0.source.id == sourceID && $0.destination.id == destinationID
            }) {
                return .taken
            }
        }
        if Self.tidied(name).unicodeScalars.count > 100 { return .longName }
        if !usesOriginalTitle, Self.tidied(titleText).unicodeScalars.count > 200 {
            return .longTitle
        }
        return nil
    }

    /// Available lookahead options in weeks, always including the rule's current value.
    var weeks: [UInt32] {
        Set([1, 2, 4, 8, 12, 26, 52, options.weeksAhead]).sorted()
    }

    /// Builds the `MirroringRuleDraft` for persistence. An empty custom title falls back to the
    /// engine default.
    var draft: MirroringRuleDraft {
        let name = Self.tidied(name)
        var options = options
        options.title = usesOriginalTitle ? .original : .text(text: Self.tidied(titleText))
        return MirroringRuleDraft(
            id: rule?.id, name: name.isEmpty ? nil : name, enabled: enabled,
            sourceId: sourceID ?? "", destinationId: destinationID ?? "", options: options,
            synced: synced)
    }

    private static func tidied(_ text: String) -> String {
        text.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    /// Saves the rule and returns true on success.
    func save() async -> Bool {
        guard problem == nil, !isSaving else { return false }
        isSaving = true
        defer { isSaving = false }
        failure = nil
        let draft = draft
        do {
            _ = try await engine.run { try $0.saveMirroringRule(draft: draft) }
            return true
        } catch {
            failure = UserNotice(error, during: .changeMirroring)
            return false
        }
    }
}
