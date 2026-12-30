import AuthenticationServices
import Foundation
import Synchronization

/// Opens a sign-in URL in a browser session and returns the callback redirect URL.
protocol SignInBrowser: AnyObject {
    /// Returns the redirect URL. Throws `SignInBrowserError.canceled` if the user closes the page
    /// or the calling task is canceled.
    func authenticate(at url: URL, callbackScheme: String) async throws -> URL
}

nonisolated enum SignInBrowserError: Error {
    case canceled
    /// The system could not open the sign-in page.
    case unavailable
}

/// Uses `ASWebAuthenticationSession` (default browser on macOS, browser sheet on iOS) so Google
/// receives a real browser session and the system routes the callback directly without registering
/// a URL scheme.
final class SystemSignInBrowser: SignInBrowser {
    /// Holds a single session and its presentation anchor so sessions stay isolated.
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

    /// Active window to present the authentication sheet from.
    private static var window: ASPresentationAnchor? {
        #if os(macOS)
            NSApp.keyWindow ?? NSApp.mainWindow ?? NSApp.windows.first(where: \.isVisible)
        #else
            UIApplication.shared.connectedScenes.compactMap { ($0 as? UIWindowScene)?.keyWindow }
                .first
        #endif
    }
}

/// Ensures the continuation resolves once from the first completion, launch failure, or cancellation.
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
