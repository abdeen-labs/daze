import DazeFFI
import Foundation

/// Takes the person through a removal: what it would do, a new recovery key if the engine says
/// that one is needed, and carrying it out.
///
/// Everything shown comes from the engine's plan. A change to what is removed makes a new plan,
/// and every new plan has to be agreed to again.
@Observable
final class RemovalModel {
    enum Phase: Equatable {
        case planning
        case reviewing
        case writingKey
        case removing
        case done
        /// The server couldn't be reached. The engine goes on by itself.
        case goesOnLater
        /// The devices are out, but the recovery key that the person wrote down isn't in force.
        case keyNotInstalled(String)
        case failed(String)
    }

    private(set) var phase = Phase.planning
    /// What the plan says.
    private(set) var view: RemovalView?
    /// Something changed after the person agreed, so they are asked again.
    private(set) var changedMeanwhile = false
    /// The person knows every device that stays.
    var knowsAll = false
    /// The person says that they replaced the recovery key themselves.
    var ownsChange = false
    /// The new recovery key's own steps, while `phase` is `writingKey`.
    private(set) var recoveryKey: RecoveryKeyModel?

    private(set) var requested: [String]
    @ObservationIgnored private let sync: SyncModel
    /// The key that the person wrote down is the one that works. Only what the engine took
    /// counts: a plan made after the key was written may not need it anymore.
    private(set) var installedNewKey = false
    /// The last attempt handed the written key to the engine.
    private(set) var submittedNewKey = false
    @ObservationIgnored private var removal: Removal?
    private var writtenKey: WrittenRecoveryKey?

    /// With no devices, only the account's keys are replaced, and its device list is repaired if
    /// it has to be.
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

    /// The person doesn't know this one.
    func alsoRemove(_ id: String) async {
        guard canAlsoRemove(id) else { return }
        requested.append(id)
        await plan()
    }

    func canAlsoRemove(_ id: String) -> Bool {
        id != sync.thisDeviceID && !requested.contains(id)
    }

    /// The device that replaced the recovery key, if that wasn't the person and it can go too.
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

    /// The devices that stay, besides the one this runs on.
    var others: [ListedDeviceView] {
        view?.remaining.filter { $0.id != sync.thisDeviceID } ?? []
    }

    var canGoOn: Bool {
        phase == .reviewing && (others.isEmpty || knowsAll) && (!asksAboutChange || ownsChange)
    }

    /// Has a new recovery key written down first, if the plan needs one, and removes then.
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

    /// Goes on once the new key is written down.
    func finish(with key: WrittenRecoveryKey) async {
        guard phase == .writingKey else { return }
        writtenKey = key
        recoveryKey = nil
        await remove()
    }

    var hasWrittenKey: Bool { writtenKey != nil }

    /// The person wrote down a new recovery key, and it isn't certain yet that it is the one
    /// that works.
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
                // Another device may have removed some of them already.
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

    /// Puts the key that the person wrote down in force although the plan that was carried out
    /// didn't need it. Otherwise they'd hold two papers, of which nobody can say which one
    /// counts: an earlier attempt may have installed the new one. With a key that is in force
    /// already, the engine does nothing.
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
