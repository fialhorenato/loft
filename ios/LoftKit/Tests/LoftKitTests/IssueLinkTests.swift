import XCTest
@testable import LoftKit

final class IssueLinkTests: XCTestCase {
    private let host = "my-mac.ts.net"

    func testAMarkdownLinkToAnIssue() {
        XCTAssertEqual(IssueLink.ids(in: "Start [Loft issue links](/issues/abc-123) when you can.", loftHost: host), ["abc-123"])
    }

    func testAFullURLOnTheConnectedLoft() {
        XCTAssertEqual(IssueLink.ids(in: "See http://my-mac.ts.net:4000/issues/t1 and [it](https://MY-MAC.ts.net/issues/t2/)", loftHost: host), ["t1", "t2"])
    }

    func testABareURLAtTheEndOfASentenceLeavesItsPunctuationOut() {
        XCTAssertEqual(IssueLink.ids(in: "Take a look at http://localhost:20091/issues/tk-1022.", loftHost: host), ["tk-1022"])
        XCTAssertEqual(IssueLink.ids(in: "See http://my-mac.ts.net/issues/t1, http://my-mac.ts.net/issues/t2?! and 'http://my-mac.ts.net/issues/t3'", loftHost: host), ["t1", "t2", "t3"])
    }

    func testAFloodOfLinkOpenersParsesQuickly() {
        let start = Date()
        XCTAssertEqual(IssueLink.ids(in: String(repeating: "](", count: 50_000) + " [a](/issues/t1)", loftHost: host), ["t1"])
        XCTAssertLessThan(Date().timeIntervalSince(start), 2)
    }

    func testAnotherHostIsNotALoftIssue() {
        XCTAssertEqual(IssueLink.ids(in: "[Redmine](https://redmine.example.com/issues/42) https://other.example/issues/t1", loftHost: host), [])
        XCTAssertNil(IssueLink.id(from: URL(string: "https://redmine.example.com/issues/42")!, loftHost: host))
        XCTAssertNil(IssueLink.id(from: URL(string: "https://my-mac.ts.net/issues/t1")!, loftHost: nil), "no Loft connected: only relative links")
    }

    func testEachIssueOnceInOrder() {
        XCTAssertEqual(IssueLink.ids(in: "[a](/issues/t2) [b](/issues/t1) [c](/issues/t2)", loftHost: host), ["t2", "t1"])
    }

    func testOtherLinksAreNotIssues() {
        let text = """
        [PR](https://github.com/octo/loft/pull/12) [GitHub issue](https://github.com/octo/loft/issues/42)
        [agent](/agents/dev) [comments](/issues/t1/comments) mailto:x@y.z /issues/t9 in plain text
        """
        XCTAssertEqual(IssueLink.ids(in: text, loftHost: "github.com"), [])
    }

    func testLinksInsideCodeGetNoCardButOneWithATitleDoes() {
        let text = """
        Link it as `[title](/issues/t1)` in your reply.
        ```md
        [x](/issues/t2)
        ```
        ~~~
        http://localhost/issues/t3
        ~~~
        Real: [t4](/issues/t4 "Offline mode") and ``[t5](/issues/t5)``
        """
        XCTAssertEqual(IssueLink.ids(in: text, loftHost: host), ["t4"])
        XCTAssertEqual(IssueLink.ids(in: "[a](/issues/t1)\n```\n[b](/issues/t2)", loftHost: host), ["t1"], "an unclosed fence runs to the end")
    }

    func testIdsAreMatchedLowercase() {
        XCTAssertEqual(IssueLink.id(from: URL(string: "/issues/ABC-123")!, loftHost: host), "abc-123")
        XCTAssertEqual(IssueLink.ids(in: "[a](/issues/T1) [b](/issues/t1)", loftHost: host), ["t1"])
    }

    func testLoopbackHostsAreThisLoft() {
        for l in ["http://localhost:5173/issues/t1", "http://127.0.0.1:7420/issues/t1", "http://0.0.0.0/issues/t1", "http://[::1]:7420/issues/t1"] {
            XCTAssertEqual(IssueLink.id(from: URL(string: l)!, loftHost: host), "t1", l)
        }
        XCTAssertEqual(IssueLink.id(from: URL(string: "http://localhost/issues/t1")!, loftHost: nil), "t1")
        XCTAssertNil(IssueLink.id(from: URL(string: "http://localhost.evil.com/issues/t1")!, loftHost: host))
    }

    func testIdFromURL() {
        XCTAssertEqual(IssueLink.id(from: URL(string: "/issues/t1")!, loftHost: host), "t1")
        XCTAssertNil(IssueLink.id(from: URL(string: "loft://issues/t1")!, loftHost: host))
        XCTAssertNil(IssueLink.id(from: URL(string: "/issues/")!, loftHost: host))
    }
}
