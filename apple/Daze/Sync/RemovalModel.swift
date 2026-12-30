import DazeFFI
import Foundation

/// Coordinates device removal: planning changes, generating a new recovery key if required, and
/// applying the removal.
///
/// The engine's plan drives the UI. Changing the removal list creates a new plan that must be
/// reconfirmed.
@Observable
final class RemovalModel {
    enum Phase: Equatable {
        case planning
        case reviewing
        case writingKey
        case removing
        case done
        /// Server unreachable; the engine retries automatically.
        case goesOnLater
        /// Devices were removed, but the new recovery key isn't active yet.
        case keyNotInstalled(String)
        case failed(String)
    }

    private(set) var phase = Phase.planning
    /// Current removal plan from the engine.
    private(set) var view: RemovalView?
    /// True when account state changed mid-flow, requiring reconfirmation.
    private(set) var changedMeanwhile = false
    /// User confirmed they recognize all remaining devices.
    var knowsAll = false
    /// User confirmed they made the recent recovery key change.
    var ownsChange = false
    /// Recovery key flow state while `phase` is `writingKey`.
    private(set) var recoveryKey: RecoveryKeyModel?

    private(set) var requested: [String]
    @ObservationIgnored private let sync: SyncModel
    /// True once the newly saved recovery key is confirmed active by the engine.
    private(set) var installedNewKey = false
    /// True when the last removal attempt included the new recovery key.
    private(set) var submittedNewKey = false
    @ObservationIgnored private var removal: Removal?
    private var writtenKey: WrittenRecoveryKey?

    /// Pass an empty array to rotate account keys and repair the device list without removing a
    /// device.
    init(removing ids: [String], sync: SyncModel) {
        requested = ids
        self.sync = sync
    }

    // MARK: Planning

    func plan() async {
        phase = .planning
        (knowsAll, ownsChange) = (false, false)
        do {
            let removal = try await sync.planRemoval(of: requested)
            self.removal = removal
            view = removal.view()
            phase = .reviewing
        } catch {
            fail(error)
        }
    }

    /// Adds an unrecognized device to the removal list and replans.
    func alsoRemove(_ id: String) async {
        guard canAlsoRemove(id) else { return }
        requested.append(id)
        await plan()
    }

    func canAlsoRemove(_ id: String) -> Bool {
        id != sync.thisDeviceID && !requested.contains(id)
    }

    /// Device that replaced the recovery key, if it can be added to the removal list.
    var suspect: ListedDeviceView? {
        guard case .askAboutChange(let by?, _) = view?.recovery, canAlsoRemove(by.id) else {
            return nil
        }
        return by
    }

    // MARK: Agreeing

    var needsNewKey: Bool {
        switch view?.recovery {
        case .mustReplace, .mustReplaceAnyway: true
        case .keep, .askAboutChange, nil: false
        }
    }

    private var asksAboutChange: Bool {
        if case .askAboutChange = view?.recovery { true } else { false }
    }

    /// Remaining devices other than this device.
    var others: [ListedDeviceView] {
        view?.remaining.filter { $0.id != sync.thisDeviceID } ?? []
    }

    var canGoOn: Bool {
        phase == .reviewing && (others.isEmpty || knowsAll) && (!asksAboutChange || ownsChange)
    }

    /// Prompts for a new recovery key if required, then executes the removal.
    func goOn() async {
        guard canGoOn else { return }
        if needsNewKey, writtenKey == nil {
            let model = RecoveryKeyModel(sync: sync)
            recoveryKey = model
            phase = .writingKey
            await model.load()
        } else {
            await remove()
        }
    }

    /// Continues removal once the user confirms the new recovery key.
    func finish(with key: WrittenRecoveryKey) async {
        guard phase == .writingKey else { return }
        writtenKey = key
        recoveryKey = nil
        await remove()
    }

    var hasWrittenKey: Bool { writtenKey != nil }

    /// True if a new recovery key was confirmed by the user but isn't confirmed active yet.
    var hasUnsettledKey: Bool {
        guard writtenKey != nil else { return false }
        return !installedNewKey
    }

    private func remove() async {
        guard let removal, let view else { return }
        phase = .removing
        let submitted = needsNewKey ? writtenKey : nil
        submittedNewKey = submitted != nil
        do {
            let outcome = try await sync.remove(
                removal, of: requested, keeping: view.remaining.map(\.id),
                newRecoveryKey: submitted)
            switch outcome {
            case .done:
                installedNewKey = submitted != nil
                if writtenKey != nil, !installedNewKey {
                    await installWrittenKey()
                } else {
                    phase = .done
                }
            case .confirmAgain:
                changedMeanwhile = true
                // Another device may have already removed some of these.
                if let devices = sync.devices?.devices {
                    requested.removeAll { id in !devices.contains { $0.id == id } }
                }
                await plan()
            }
        } catch let error as SyncError where error == .Offline || error == .Busy {
            phase = .goesOnLater
        } catch {
            fail(error)
        }
    }

    /// Installs a previously confirmed recovery key even when a revised plan didn't require it,
    /// avoiding ambiguity over which key is active. No-op if already active.
    func installWrittenKey() async {
        guard let writtenKey else { return }
        phase = .removing
        do {
            try await sync.replaceRecoveryKey(with: writtenKey)
            installedNewKey = true
            phase = .done
        } catch {
            phase = .keyNotInstalled(
                UserNotice(error, during: .replaceRecoveryKey).message)
        }
    }

    private func fail(_ error: any Error) {
        phase = .failed(UserNotice(error, during: .removeDevice).message)
    }
}
