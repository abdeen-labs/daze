import DazeFFI
import Foundation

/// The engine's sentences about Google are a fixed set written to be shown, without addresses
/// or identifiers. They say more than the app could, such as that Google is busy.
nonisolated enum GoogleSentence {
    /// The sentence in a network failure, or nil when the message isn't in the engine's form.
    static func inNetworkError(_ message: String) -> String? {
        let prefix = "network error: "
        guard message.hasPrefix(prefix) else { return nil }
        let text = message.dropFirst(prefix.count)
        guard text.first?.isUppercase == true, text.last == "." else { return nil }
        return shown(String(text))
    }

    /// With the apostrophes the rest of the app uses.
    static func shown(_ sentence: String) -> String {
        sentence.replacing("'", with: "’")
    }
}

/// Why a sign-in didn't work.
nonisolated enum SignInFailure: Equatable, Sendable {
    case canceled
    /// The person left out a permission that Daze can't work without.
    case missingPermission
    case blockedByAdministrator
    /// The project behind the client ID doesn't let this account in.
    case accountNotAllowed
    /// The browser came back with something that isn't this sign-in, or too late.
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

    /// The engine tells these apart only by its message. `GoogleSignInTests` holds them to
    /// what the real engine says.
    private static func reason(in message: String) -> SignInFailure? {
        let reasons: [(String, SignInFailure)] = [
            ("was canceled", .canceled),
            ("needs permission", .missingPermission),
            ("administrator", .blockedByAdministrator),
            ("isn't allowed to use this copy", .accountNotAllowed),
            ("isn't the end of a sign-in", .notThisSignIn),
            ("no longer valid", .notThisSignIn),
        ]
        return reasons.first { message.contains($0.0) }?.1
    }

    var message: String {
        switch self {
        case .canceled: String(localized: "Signing in was canceled.")
        case .missingPermission:
            String(localized: "Daze needs permission to see your calendars and to change their events. Sign in again and leave both selected.")
        case .blockedByAdministrator:
            String(localized: "This account’s administrator doesn’t let Daze use its calendars.")
        case .accountNotAllowed:
            String(localized: "This Google account isn’t allowed to use this copy of Daze.")
        case .notThisSignIn:
            String(localized: "The sign-in didn’t finish or took too long. Start again from Daze.")
        case .browserUnavailable:
            String(localized: "The sign-in page couldn’t be opened in your browser. Try again.")
        case .other(let message): message
        }
    }
}
