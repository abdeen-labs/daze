import DazeFFI
import Foundation
import Testing

@testable import Daze

@MainActor
struct GoogleSignInTests {
    @Test func aBuildWithoutAClientIDNeverOpensTheBrowser() async {
        let bench = await GoogleBench(clientID: nil, withAccounts: false)
        #expect(!bench.google.isConfigured)
        await bench.google.signIn(accountID: nil)
        #expect(bench.browser.opened.isEmpty)
        #expect(bench.google.signIn == .idle)
    }

    @Test func aClientIDTheEngineRefusesCountsAsNone() async throws {
        let engine = try TemporaryEngine()
        let google = GoogleAccounts(clientID: "not a client id", browser: FakeBrowser())
        await google.start(engine: engine.client)
        #expect(!google.isConfigured)
    }

    @Test func signingInAddsTheAccountAndFetchesItsCalendars() async {
        let bench = await GoogleBench(withAccounts: false)
        await bench.google.signIn(accountID: nil)
        #expect(bench.google.signIn == .idle)
        #expect(bench.google.accounts.map(\.name) == ["robin@example.com"])
        #expect(bench.google.syncing.isEmpty)
        #expect(
            await bench.model.wait { model in
                CalendarGroup.sidebar(calendars: model.calendars, google: model.google)
                    .contains { $0.title == "robin@example.com" && $0.calendars.count == 1 }
            })
    }

    @Test func signingInAgainRevivesTheSameAccount() async {
        let bench = await GoogleBench()
        #expect(bench.google.account(id: "home-google")?.needsSignIn == true)
        let calls = await bench.calls { await bench.google.signIn(accountID: "home-google") }
        #expect(calls.first == .beginSignIn("home-google"))
        #expect(bench.google.account(id: "home-google")?.needsSignIn == false)
        #expect(bench.google.accounts.count == 2)
    }

    @Test func closingTheBrowserIsNotAnError() async {
        let bench = await GoogleBench(.fails(.canceled))
        await bench.google.signIn(accountID: nil)
        #expect(bench.google.signIn == .idle)
        #expect(bench.google.accounts.count == 2)
    }

    @Test func aBrowserThatWontOpenLeavesAWayToTryAgain() async {
        let bench = await GoogleBench(.fails(.unavailable))
        await bench.google.signIn(accountID: "home-google")
        guard case .failed(let account, _) = bench.google.signIn else {
            Issue.record("\(bench.google.signIn)")
            return
        }
        #expect(account == "home-google")
        bench.browser.answer = .redirect("code=ok&state=STATE")
        await bench.google.signIn(accountID: account)
        #expect(bench.google.signIn == .idle)
    }

    @Test func cancelingFreesTheWayForAnotherSignIn() async {
        let bench = await GoogleBench(.waits)
        bench.google.startSignIn()
        #expect(await bench.model.wait { _ in !bench.browser.opened.isEmpty })
        // A second page would leave the first one's answer without a taker.
        bench.google.startSignIn()
        bench.google.cancelSignIn()
        #expect(bench.google.signIn == .idle)
        #expect(bench.browser.opened.count == 1)

        bench.browser.answer = .redirect("code=ok&state=STATE")
        await bench.google.signIn(accountID: nil)
        #expect(bench.google.accounts.count == 3)
        #expect(bench.google.signIn == .idle)
    }

    /// The engine's own answers, which arrive before it would contact Google.
    @Test(arguments: [
        ("error=access_denied&state=STATE", SignInFailure.canceled),
        ("error=admin_policy_enforced&state=STATE", .blockedByAdministrator),
        ("error=org_internal&state=STATE", .accountNotAllowed),
        ("error=access_denied&state=another", .notThisSignIn),
    ])
    func saysWhyTheRealEngineTurnedASignInDown(query: String, reason: SignInFailure) async throws {
        let engine = try TemporaryEngine()
        let google = GoogleAccounts(
            clientID: "1-test.apps.googleusercontent.com", browser: FakeBrowser(.redirect(query)))
        await google.start(engine: engine.client)
        await google.signIn(accountID: nil)
        #expect(
            google.signIn
                == (reason == .canceled
                    ? .idle : .failed(accountID: nil, message: reason.message)))
        #expect(google.accounts.isEmpty)
    }

    @Test func theNetworkReturningRefreshesOnlyAccountsWithAWorkingLogin() async {
        let bench = await GoogleBench()
        let (returns, network) = AsyncStream.makeStream(of: Void.self)
        bench.google.refresh(whenever: returns)
        let calls = await bench.calls {
            network.yield()
            _ = await bench.model.wait { _ in
                bench.engine.googleCalls.contains(.refreshAccount("studio"))
            }
            network.finish()
            try? await Task.sleep(for: .milliseconds(50))
        }
        #expect(!calls.contains(.refreshAccount("home-google")))
    }

    @Test func googlesReasonsAreShownButOtherNetworkDetailIsNot() {
        func message(_ text: String) -> String {
            UserNotice(DazeError.Network(message: text), during: .changeSharing).message
        }
        #expect(
            message("network error: Google couldn't be reached.") == "Google couldn’t be reached.")
        let raw = "network error: error sending request for url (https://example.com/secret)"
        #expect(!message(raw).contains("example.com"))
    }
}
