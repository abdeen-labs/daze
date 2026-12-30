import DazeFFI
import Foundation

/// The mirroring page's state.
@Observable
final class MirroringSettingsModel {
    /// Nil until the rules have loaded.
    let rules = OptimisticValue<[MirroringRuleView]?>(nil)
    let showsCopies = OptimisticValue(false)
    /// The IDs of the calendars that can receive copies.
    private(set) var destinations: [String] = []

    @ObservationIgnored private let commands: SettingsCommands

    init(commands: SettingsCommands) {
        self.commands = commands
    }

    /// Loads now, and again every half a minute until the task is canceled: a run that changes
    /// nothing isn't reported.
    func keepLoading() async {
        while !Task.isCancelled {
            await load()
            try? await Task.sleep(for: .seconds(30), tolerance: .seconds(5))
        }
    }

    func load() async {
        let loaded = await commands.perform(.loadSettings) {
            (try $0.mirroringRules(), try $0.mirroringDestinations(), try $0.showsMirroredCopies())
        }
        guard let loaded else { return }
        rules.receive(loaded.0)
        if destinations != loaded.1 { destinations = loaded.1 }
        showsCopies.receive(loaded.2)
    }

    func setEnabled(_ enabled: Bool, ruleID: String) async {
        guard var changed = rules.value,
            let index = changed.firstIndex(where: { $0.id == ruleID })
        else { return }
        changed[index].enabled = enabled
        await rules.change(to: changed) {
            await commands.perform(.changeMirroring) {
                try $0.setMirroringRuleEnabled(ruleId: ruleID, enabled: enabled)
            } != nil
        }
    }

    func delete(ruleID: String, keepingCopies: Bool) async {
        guard var changed = rules.value else { return }
        changed.removeAll { $0.id == ruleID }
        await rules.change(to: changed) {
            await commands.perform(.changeMirroring) {
                try $0.deleteMirroringRule(ruleId: ruleID, keepCopies: keepingCopies)
            } != nil
        }
    }

    /// The user says that the calendar the rule waits for is the one it copies from.
    func confirm(calendarID: String, ruleID: String) async {
        await commands.perform(.changeMirroring) {
            try $0.confirmMirroringSource(ruleId: ruleID, calendarId: calendarID)
        }
    }

    func setShowsCopies(_ shows: Bool) async {
        await showsCopies.change(to: shows) {
            await commands.perform(.changeMirroring) {
                try $0.setShowsMirroredCopies(shows: shows)
            } != nil
        }
    }
}
