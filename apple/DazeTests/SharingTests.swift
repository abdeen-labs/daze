import DazeFFI
import Foundation
import Testing

@testable import Daze

@MainActor
struct SharingTests {
    let bench: GoogleBench
    let sharing: SharingModel

    init() async {
        bench = await GoogleBench()
        sharing = SharingModel(
            calendarID: "g-launch", ownAddress: "Alex@Studio.example.com",
            engine: bench.model.engine)
        await sharing.load()
    }

    private func rule(_ id: String) -> SharingRuleView? { sharing.rules.first { $0.id == id } }

    @Test func aRoleChangeIsSentWithTheChoiceToNotify() async throws {
        sharing.notifies = false
        let priya = try #require(rule("user:priya@example.com"))
        await sharing.setRole(.reader, of: priya)
        #expect(rule(priya.id)?.role == .reader)
        #expect(
            bench.engine.googleCalls.last
                == .changeRule("g-launch", priya.id, .reader, notify: false))
    }

    @Test func refusedChangesAreTakenBackInPlace() async throws {
        let before = sharing.rules
        let priya = try #require(rule("user:priya@example.com"))
        bench.engine.updateGoogle { $0.nextFailure = .ReadOnly(message: "") }
        await sharing.setRole(.owner, of: priya)
        #expect(sharing.rules == before)
        #expect(sharing.failure != nil)
        bench.engine.updateGoogle { $0.nextFailure = .Network(message: "") }
        await sharing.remove(priya)
        #expect(sharing.rules == before)
        #expect(sharing.busy.isEmpty)
    }

    @Test func thePersonCantLockThemselvesOut() async throws {
        let own = try #require(rule("user:alex@studio.example.com"))
        let calls = await bench.calls {
            await sharing.remove(own)
            await sharing.setRole(.reader, of: own)
        }
        #expect(calls.isEmpty)
        #expect(rule(own.id)?.role == .owner)
    }

    @Test func sharingWithAGroupSendsItsAddressAndRole() async {
        sharing.newAddress = "  crew@example.com "
        sharing.newKind = .group
        sharing.newRole = .writer
        await sharing.add()
        #expect(
            bench.engine.googleCalls.last
                == .share("g-launch", .group(email: "crew@example.com"), .writer, notify: true))
        #expect(sharing.rules.last?.grantee == .group(email: "crew@example.com"))
        #expect(sharing.newAddress.isEmpty)
    }

    @Test func sharingWithSomeoneAgainReplacesTheirRole() async {
        let count = sharing.rules.count
        sharing.newAddress = "priya@example.com"
        sharing.newRole = .freeBusy
        await sharing.add()
        #expect(sharing.rules.count == count)
        #expect(rule("user:priya@example.com")?.role == .freeBusy)
    }

    @Test(arguments: ["priya", "a@b", "a b@example.com", "a@example.com, b@example.com", "@x.com"])
    func whatIsntOneAddressIsNotSent(text: String) async {
        sharing.newAddress = text
        let calls = await bench.calls { await sharing.add() }
        #expect(calls.isEmpty)
        #expect(sharing.failure != nil)
        #expect(sharing.newAddress == text)
    }

    @Test func aWholeOrganizationCanOnlyBeGivenAView() throws {
        let domain = try #require(rule("domain:studio.example.com"))
        #expect(SharingModel.roles(for: domain) == [.freeBusy, .reader])
        let editing = SharingRuleView(id: "d", grantee: domain.grantee, role: .writer)
        #expect(SharingModel.roles(for: editing).contains(.writer))
    }
}
