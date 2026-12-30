import DazeFFI
import Foundation
import SwiftUI

/// The alerts page: the app defaults and the rules, highest priority first.
@Observable
final class AlertSettingsModel {
    /// Nil until the settings have loaded.
    let settings = OptimisticValue<AlertSettings?>(nil)
    @ObservationIgnored private let commands: SettingsCommands

    init(commands: SettingsCommands) {
        self.commands = commands
    }

    var rules: [AlertRuleView] { settings.value?.rules ?? [] }

    func load() async {
        if let loaded = await commands.perform(.loadSettings, { try $0.alertSettings() }) {
            settings.receive(loaded)
        }
    }

    // MARK: Defaults

    func setTimedDefaults(_ alerts: [AlertSpecView]) async {
        await changeDefaults { $0.timed = alerts }
    }

    func setAllDayDefaults(_ alerts: [AlertSpecView]) async {
        await changeDefaults { $0.allDay = alerts }
    }

    private func changeDefaults(_ body: (inout AlertDefaultsView) -> Void) async {
        guard var changed = settings.value else { return }
        body(&changed.appDefaults)
        let defaults = changed.appDefaults
        await settings.change(to: changed) {
            await commands.perform(.changeAlerts) {
                try $0.setAppAlertDefaults(defaults: defaults)
            } != nil
        }
    }

    // MARK: Rules

    func setEnabled(_ enabled: Bool, ruleID: String) async {
        guard var changed = settings.value,
            let index = changed.rules.firstIndex(where: { $0.id == ruleID })
        else { return }
        changed.rules[index].enabled = enabled
        let rule = changed.rules[index]
        await settings.change(to: changed) {
            await commands.perform(.changeAlerts) { try $0.saveAlertRule(rule: rule) } != nil
        }
    }

    func delete(ruleID: String) async {
        guard var changed = settings.value else { return }
        changed.rules.removeAll { $0.id == ruleID }
        await settings.change(to: changed) {
            await commands.perform(.changeAlerts) { try $0.deleteAlertRule(ruleId: ruleID) } != nil
        }
    }

    /// Puts rules in front of another one, or last when `next` is nil.
    func move(_ ruleIDs: [String], before next: String?) async {
        guard var changed = settings.value else { return }
        let order = ListOrder.moving(ruleIDs, before: next, in: changed.rules.map(\.id))
        changed.rules = order.compactMap { id in changed.rules.first { $0.id == id } }
        await settings.change(to: changed) {
            await commands.perform(.changeAlerts) { try $0.reorderAlertRules(ruleIds: order) }
                != nil
        }
    }

    /// Moves a rule by one position, for keyboard and menu reordering.
    func move(ruleID: String, by offset: Int) async {
        let ids = rules.map(\.id)
        guard let order = ListOrder.moving(ruleID, by: offset, in: ids), let at = order.firstIndex(of: ruleID)
        else { return }
        await move([ruleID], before: order.dropFirst(at + 1).first)
    }
}

extension ReorderDifference where ItemID == String {
    /// The item the dragged ones go in front of, or nil for the end.
    nonisolated var next: String? {
        switch destination.position {
        case .before(let id): id
        case .end: nil
        }
    }
}

/// Reordering as plain list math.
nonisolated enum ListOrder {
    /// `ids` with `moved` taken out and put back, in the order given, in front of `next`, or
    /// at the end when `next` is nil or gone.
    static func moving(_ moved: [String], before next: String?, in ids: [String]) -> [String] {
        // Dropping an item in front of itself means in front of whatever follows it.
        var next = next
        if let first = next, moved.contains(first), let index = ids.firstIndex(of: first) {
            next = ids[index...].first { !moved.contains($0) }
        }
        let present = moved.filter(ids.contains)
        var result = ids.filter { !present.contains($0) }
        let index = next.flatMap { result.firstIndex(of: $0) } ?? result.endIndex
        result.insert(contentsOf: present, at: index)
        return result
    }

    /// `ids` with one of them moved by `offset` places, or nil when there is no such place.
    static func moving(_ id: String, by offset: Int, in ids: [String]) -> [String]? {
        guard let index = ids.firstIndex(of: id), ids.indices.contains(index + offset) else {
            return nil
        }
        var result = ids
        result.remove(at: index)
        result.insert(id, at: index + offset)
        return result
    }

    /// The full order after the items of one group were put in a new order. Everything else
    /// keeps its place, even when groups are mixed together in the full order.
    static func applying(_ group: [String], to ids: [String]) -> [String] {
        let members = Set(group)
        var next = group.makeIterator()
        return ids.map { members.contains($0) ? next.next() ?? $0 : $0 }
    }
}
