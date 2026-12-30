import Foundation

/// Links that come from events. Anyone who can put an event in a calendar chooses them, so
/// only web addresses are ever opened.
nonisolated enum WebLink {
    /// The URL when it is safe to open: http or https, with a host. Every link the app opens
    /// from an event goes through here.
    static func url(_ url: URL?) -> URL? {
        guard let url, let scheme = url.scheme?.lowercased(), ["http", "https"].contains(scheme),
            let host = url.host(), !host.isEmpty
        else { return nil }
        return url
    }

    static func url(_ text: String?) -> URL? {
        url(text.flatMap { URL(string: $0.trimmingCharacters(in: .whitespacesAndNewlines)) })
    }

    /// What someone typed into a link field as a full address: "example.com/a" becomes
    /// "https://example.com/a". Nil when it isn't a web address.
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

    /// Text with its web addresses made into links. Other kinds, such as phone numbers, mail
    /// addresses and custom schemes, stay plain text.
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

    /// A short name for a link: its host without "www.", and "…" when there is more.
    static func displayName(_ url: URL) -> String {
        let host = url.host() ?? url.absoluteString
        let name = host.hasPrefix("www.") ? String(host.dropFirst(4)) : host
        return url.path().count > 1 || url.query() != nil ? name + "/…" : name
    }
}
