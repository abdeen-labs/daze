import Foundation

/// Validation and formatting for untrusted event URLs. Because any calendar contributor can
/// supply links, only `http` and `https` URLs are opened.
nonisolated enum WebLink {
    /// Returns `url` if it uses `http` or `https` with a non-empty host, otherwise nil.
    /// All event links opened by the app must pass through this check.
    static func url(_ url: URL?) -> URL? {
        guard let url, let scheme = url.scheme?.lowercased(), ["http", "https"].contains(scheme),
            let host = url.host(), !host.isEmpty
        else { return nil }
        return url
    }

    static func url(_ text: String?) -> URL? {
        url(text.flatMap { URL(string: $0.trimmingCharacters(in: .whitespacesAndNewlines)) })
    }

    /// Normalizes user-entered URL text, prepending `https://` when no scheme is present (e.g.,
    /// "example.com/a" -> "https://example.com/a"). Returns nil for invalid web URLs.
    static func completed(_ text: String) -> String? {
        let text = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.contains(where: \.isWhitespace) else { return nil }
        if text.contains("://") { return url(text) == nil ? nil : text }
        let completed = "https://" + text
        guard let url = url(completed), url.user() == nil, let host = url.host(),
            host.contains(".")
        else { return nil }
        return completed
    }

    /// Returns true if two URLs refer to the same destination, comparing scheme and host
    /// case-insensitively and ignoring a bare trailing slash.
    static func areSame(_ one: String, _ other: String) -> Bool {
        func parts(_ text: String) -> URLComponents? {
            let text = text.trimmingCharacters(in: .whitespacesAndNewlines)
            guard var parts = URLComponents(string: text) else { return nil }
            parts.scheme = parts.scheme?.lowercased()
            parts.host = parts.host?.lowercased()
            if parts.path == "/" { parts.path = "" }
            return parts
        }
        guard let first = parts(one), let second = parts(other) else { return one == other }
        return first == second
    }

    /// Returns `text` with detected `http`/`https` URLs converted into clickable links. Non-web
    /// schemes (phone numbers, email addresses, custom schemes) remain plain text.
    static func linked(_ text: String) -> AttributedString {
        var result = AttributedString(text)
        guard
            let detector = try? NSDataDetector(
                types: NSTextCheckingResult.CheckingType.link.rawValue)
        else { return result }
        let matches = detector.matches(in: text, range: NSRange(text.startIndex..., in: text))
        for match in matches {
            guard let url = url(match.url), let range = Range(match.range, in: text),
                let linkRange = Range(range, in: result)
            else { continue }
            result[linkRange].link = url
        }
        return result
    }

    /// Compact display label for a URL: host without a leading "www.", plus "/…" if a path or
    /// query is present.
    static func displayName(_ url: URL) -> String {
        let host = url.host() ?? url.absoluteString
        let name = host.hasPrefix("www.") ? String(host.dropFirst(4)) : host
        return url.path().count > 1 || url.query() != nil ? name + "/…" : name
    }
}
