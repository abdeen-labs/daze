import Foundation
import Testing

@testable import Daze

struct WebLinkTests {
    @Test(arguments: [
        "https://example.com/a?b=c", "http://example.com", "HTTPS://EXAMPLE.COM", " https://a.example ",
    ])
    func webAddressesOpen(text: String) {
        #expect(WebLink.url(text) != nil)
    }

    @Test(arguments: [
        "javascript:alert(1)", "file:///etc/passwd", "zoommtg://zoom.us/join", "tel:5551234",
        "mailto:a@example.com", "x-apple.systempreferences:", "data:text/html,hi", "https://",
        "https:example.com", "example.com", "", "//example.com",
    ])
    func nothingElseOpens(text: String) {
        #expect(WebLink.url(text) == nil)
    }

    @Test func onlyWebAddressesInNotesBecomeLinks() {
        let text = "Menu: https://example.com/menu, mail a@example.com, call 555-123-4567 "
            + "or file:///etc/passwd or zoommtg://zoom.us/join"
        let linked = WebLink.linked(text)
        #expect(String(linked.characters) == text)
        #expect(linked.runs.compactMap(\.link) == [URL(string: "https://example.com/menu")!])
    }

    @Test func typedLinksAreCompleted() {
        #expect(WebLink.completed("example.com/a") == "https://example.com/a")
        #expect(WebLink.completed("example.com:8080") == "https://example.com:8080")
        #expect(WebLink.completed(" http://example.com ") == "http://example.com")
        for bad in ["javascript:alert(1)", "mailto:a@example.com", "ftp://example.com", "room 4", ""] {
            #expect(WebLink.completed(bad) == nil)
        }
    }
}
