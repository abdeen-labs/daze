import DazeFFI
import Foundation

/// User-facing status sentences produced by the engine for Google operations.
nonisolated enum GoogleSentence {
    /// Extracts the sentence from a network error, or nil if it is not a user-facing engine message.
    static func inNetworkError(_ message: String) -> String? {
        let prefix = "network error: "
        guard message.hasPrefix(prefix) else { return nil }
        let text = message.dropFirst(prefix.count)
        guard text.first?.isUppercase == true, text.last == "." else { return nil }
        return shown(String(text))
    }

    /// Replaces straight apostrophes with typographic ones.
    static func shown(_ sentence: String) -> String {
        sentence.replacing("'", with: "’")
    }
}

/// Reason a Google sign-in attempt failed.
nonisolated enum SignInFailure: Equatable, Sendable {
    case canceled
    /// The user declined a required calendar permission.
    case missingPermission
    case blockedByAdministrator
    /// The OAuth client restricts access for this account.
    case accountNotAllowed
    /// The redirect did not match an active sign-in or expired.
    case notThisSignIn
    case browserUnavailable
    case other(String)

    init(_ error: any Error) {
        switch error {
        case SignInBrowserError.canceled, is CancellationError: self = .canceled
        case SignInBrowserError.unavailable: self = .browserUnavailable
        case DazeError.InvalidInput(let message, _): self = Self.reason(in: message) ?? Self.other(for: error)
        default: self = Self.other(for: error)
        }
    }

    private static func other(for error: any Error) -> SignInFailure {
        .other(UserNotice(error, during: .signIn).message)
    }

    /// Maps engine error messages to typed sign-in failures. Verified by `GoogleSignInTests`.
    private static func reason(in message: String) -> SignInFailure? {
        let reasons: [(String, SignInFailure)] = [
            ("was canceled", .canceled),
            ("missing required", .missingPermission),
            ("needs permission", .missingPermission),
            ("administrator", .blockedByAdministrator),
            ("not allowed to sign in", .accountNotAllowed),
            ("isn't allowed to use this copy", .accountNotAllowed),
            ("does not match an active request", .notThisSignIn),
            ("session expired", .notThisSignIn),
            ("isn't the end of a sign-in", .notThisSignIn),
            ("no longer valid", .notThisSignIn),
        ]
        return reasons.first { message.contains($0.0) }?.1
    }

    var message: String {
        switch self {
        case .canceled: String(localized: "Sign-in was canceled.")
        case .missingPermission:
            String(localized: "Daze needs permission to view and edit your calendars. Sign in again and grant both.")
        case .blockedByAdministrator:
            String(localized: "Your account administrator has blocked access to Daze.")
        case .accountNotAllowed:
            String(localized: "This Google account isn’t allowed to sign in to Daze.")
        case .notThisSignIn:
            String(localized: "The sign-in session expired or didn’t complete. Try again.")
        case .browserUnavailable:
            String(localized: "Couldn’t open the sign-in page in your browser. Try again.")
        case .other(let message): message
        }
    }
}
