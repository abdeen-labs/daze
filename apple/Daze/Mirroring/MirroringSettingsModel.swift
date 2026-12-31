import DazeFFI
import Foundation

/// State for the mirroring settings pane.
@Observable
final class MirroringSettingsModel {
    /// Nil before the initial load completes.
    let rules = OptimisticValue<[MirroringRuleView]?>(nil)
    let showsCopies = OptimisticValue(false)
    /// Calendar IDs eligible to act as mirroring destinations.
    private(set) var destinations: [String] = []

    @ObservationIgnored private let commands: SettingsCommands

    init(commands: SettingsCommands) {
        self.commands = commands
    }

    /// Loads immediately and refreshes every 30 seconds until canceled, since no-op mirroring runs
    /// do not emit notifications.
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

    /// Confirms the candidate calendar as the source calendar for a rule synced from another device.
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
