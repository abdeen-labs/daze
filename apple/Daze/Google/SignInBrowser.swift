import AuthenticationServices
import Foundation
import Synchronization

/// Shows a sign-in page in the person's own browser and brings back the address it ends at.
protocol SignInBrowser: AnyObject {
    /// Returns the whole redirect. Throws `SignInBrowserError.canceled` when the person closes
    /// the page or the calling task is canceled.
    func authenticate(at url: URL, callbackScheme: String) async throws -> URL
}

nonisolated enum SignInBrowserError: Error {
    case canceled
    /// The system wouldn't show the page.
    case unavailable
}

/// `ASWebAuthenticationSession`: the default browser on the Mac (Safari if that browser
/// doesn't take part) and a secure browser sheet on iPhone. Either way it is a real browser,
/// which Google insists on. The system hands the redirect to this session alone, so the app
/// doesn't register the callback's scheme, and no other app can receive it.
final class SystemSignInBrowser: SignInBrowser {
    /// One sign-in's page and the window it belongs to. Each sign-in has its own, so that
    /// ending one can't touch the next.
    private final class Page: NSObject, ASWebAuthenticationPresentationContextProviding {
        var session: ASWebAuthenticationSession?
        let window: ASPresentationAnchor

        init(window: ASPresentationAnchor) { self.window = window }

        func presentationAnchor(for session: ASWebAuthenticationSession) -> ASPresentationAnchor {
            window
        }
    }

    func authenticate(at url: URL, callbackScheme: String) async throws -> URL {
        guard url.scheme == "https", let window = Self.window else {
            throw SignInBrowserError.unavailable
        }
        try Task.checkCancellation()
        let answer = OneAnswer()
        let page = Page(window: window)
        defer { page.session = nil }
        return try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { continuation in
                answer.wait(with: continuation)
                let session = ASWebAuthenticationSession(
                    url: url, callback: .customScheme(callbackScheme)
                ) { @Sendable redirect, error in
                    answer.give(Self.result(redirect, error))
                }
                session.presentationContextProvider = page
                page.session = session
                if !session.start() { answer.give(.failure(SignInBrowserError.unavailable)) }
            }
        } onCancel: {
            answer.give(.failure(SignInBrowserError.canceled))
            Task { @MainActor in page.session?.cancel() }
        }
    }

    private nonisolated static func result(_ redirect: URL?, _ error: (any Error)?)
        -> Result<URL, any Error>
    {
        if let redirect { return .success(redirect) }
        let isCanceled = (error as? ASWebAuthenticationSessionError)?.code == .canceledLogin
        return .failure(isCanceled ? SignInBrowserError.canceled : .unavailable)
    }

    /// The window the person asked from.
    private static var window: ASPresentationAnchor? {
        #if os(macOS)
            NSApp.keyWindow ?? NSApp.mainWindow ?? NSApp.windows.first(where: \.isVisible)
        #else
            UIApplication.shared.connectedScenes.compactMap { ($0 as? UIWindowScene)?.keyWindow }
                .first
        #endif
    }
}

/// Lets the first of several possible ends of a session count: its handler, a failed start,
/// or a cancellation that may come before anyone waits.
private nonisolated final class OneAnswer: Sendable {
    private struct State {
        var waiting: CheckedContinuation<URL, any Error>?
        var answer: Result<URL, any Error>?
    }

    private let state = Mutex(State())

    func wait(with continuation: CheckedContinuation<URL, any Error>) {
        let early = state.withLock { state in
            if state.answer == nil { state.waiting = continuation }
            return state.answer
        }
        if let early { continuation.resume(with: early) }
    }

    func give(_ answer: Result<URL, any Error>) {
        let waiting = state.withLock { state in
            guard state.answer == nil else { return CheckedContinuation<URL, any Error>?.none }
            state.answer = answer
            defer { state.waiting = nil }
            return state.waiting
        }
        waiting?.resume(with: answer)
    }
}
