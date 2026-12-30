import DazeFFI
import Foundation

/// Draft state for creating or editing a mirroring rule.
@Observable
final class MirroringEditorModel: Identifiable {
    /// What keeps the rule from being saved.
    enum Problem: Equatable {
        case noCalendars, taken, longName, longTitle

        var message: LocalizedStringResource {
            switch self {
            case .noCalendars: "Choose a calendar to copy from and one to copy to."
            case .taken: "Another rule already copies between these calendars."
            case .longName: "The name can’t be longer than 100 characters."
            case .longTitle: "The title can’t be longer than 200 characters."
            }
        }
    }

    /// The rule being edited. Its calendars can't change.
    let rule: MirroringRuleView?
    var name: String
    var enabled: Bool
    var sourceID: String? {
        didSet { if destinationID == sourceID { destinationID = nil } }
    }
    var destinationID: String?
    /// All but the title, which has its own properties.
    var options: MirroringOptionsView
    var usesOriginalTitle: Bool
    var titleText: String
    private(set) var isSaving = false
    /// Error from the last save attempt.
    private(set) var failure: UserNotice?

    @ObservationIgnored private let others: [MirroringRuleView]
    @ObservationIgnored private let engine: EngineClient

    /// Edits `rule`, or a new one when it is nil. `others` are the rest of the rules.
    init(_ rule: MirroringRuleView?, others: [MirroringRuleView], engine: EngineClient) {
        self.rule = rule
        self.others = others
        self.engine = engine
        name = rule?.name ?? ""
        enabled = rule?.enabled ?? true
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

    /// The choices for how far to look ahead, with the rule's own among them.
    var weeks: [UInt32] {
        Set([1, 2, 4, 8, 12, 26, 52, options.weeksAhead]).sorted()
    }

    /// The rule ready to save. An empty title falls back to the engine's own.
    var draft: MirroringRuleDraft {
        let name = Self.tidied(name)
        var options = options
        options.title = usesOriginalTitle ? .original : .text(text: Self.tidied(titleText))
        return MirroringRuleDraft(
            id: rule?.id, name: name.isEmpty ? nil : name, enabled: enabled,
            sourceId: sourceID ?? "", destinationId: destinationID ?? "", options: options)
    }

    private static func tidied(_ text: String) -> String {
        text.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    /// Saves the rule and returns whether that worked.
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
