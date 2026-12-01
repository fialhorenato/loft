import XCTest
@testable import LoftKit

/// Clean asks the preview with `defer=1`, so clones come unchecked (`to_check`) and Clean checks each one after (#786).
final class CleanCheckTests: XCTestCase {
    private func item(_ kind: String, label: String = "", blocked: String = "", opens: Bool = false, toCheck: Bool? = nil) -> CleanItem {
        CleanItem(agent: "a", path: "/w/a/x", rel: "x", name: "x", kind: kind, bytes: 1, changed: Date(), command: "rm -rf /w/a/x",
                  label: label, note: "", warning: "", ticked: false, blocked: blocked, opens: opens, toCheck: toCheck)
    }
    private let safe = GitCheck(state: "safe", lines: ["Clean, all pushed: safe to delete"])
    private let unsafe = GitCheck(state: "unsafe", lines: ["1 commit not pushed (main)", "Stashed changes"])

    func testTheDeferredPreviewDecodesToCheckAndAnOlderOneDoesNot() throws {
        func decode(_ extra: String) throws -> CleanItem {
            try JSONCoding.decoder.decode(CleanItem.self, from: Data("""
                {"agent": "a", "path": "/w/a/x", "rel": "x", "name": "x", "kind": "clone", "bytes": 1, "changed": "2026-12-01T10:00:00Z",
                 "command": "", "label": "", "note": "", "warning": "", "ticked": false, "blocked": "Checking git…", "opens": false\(extra)}
                """.utf8))
        }
        XCTAssertEqual(try decode(#", "to_check": true"#).toCheck, true)
        XCTAssertNil(try decode("").toCheck, "a Mac without defer sends no to_check")
    }

    func testOnlyRowsToCheckAreUnlockedAndCheckedOnOpen() {
        let rows = CleanItem.unlockingToCheck([item("clone", blocked: "Checking git…", toCheck: true), item("clone", blocked: "Working")])
        XCTAssertEqual(rows.map(\.blocked), ["", "Working"])
        XCTAssertTrue(rows[0].checksOnOpen)
        XCTAssertFalse(rows[1].checksOnOpen)
        XCTAssertFalse(item("clone").checksOnOpen, "an older Mac checked it already")
        XCTAssertFalse(item("clone", label: "main clone of loft", opens: true, toCheck: true).checksOnOpen, "a kept main clone isn't checked")
    }

    func testACloneIsTickableOnlyOnceItsCheckSaidSafe() {
        let clone = item("clone", toCheck: true)
        XCTAssertFalse(clone.tickable(after: nil), "still checking")
        XCTAssertFalse(clone.tickable(after: unsafe))
        XCTAssertFalse(clone.tickable(after: GitCheck(state: "unknown", lines: ["Can't check: unusual git config"])))
        XCTAssertTrue(clone.tickable(after: safe))
        XCTAssertTrue(item("build").tickable(after: nil), "anything else needs no check")
        XCTAssertTrue(item("clone").tickable(after: nil), "an older Mac checked it in the preview")
        XCTAssertFalse(item("build", blocked: "Working").tickable(after: nil))
    }

    func testAMainCloneFoundSafeBecomesDeletable() {
        let main = item("clone", label: "main clone of loft", opens: true, toCheck: true)
        XCTAssertFalse(main.afterCheck(unsafe).tickable(after: unsafe))
        XCTAssertTrue(main.afterCheck(safe).tickable(after: safe))
        XCTAssertEqual(item("folder", label: "reports and notes").afterCheck(safe).label, "reports and notes")
    }

    func testStatusSaysCheckingThenWhatTheCheckFound() {
        let clone = item("clone", toCheck: true)
        XCTAssertEqual(clone.status(checking: true, check: nil).text, "Checking git…")
        XCTAssertEqual(clone.status(checking: false, check: nil).text, "Check git first")
        XCTAssertEqual(clone.status(checking: false, check: safe).text, "Deletable · checked")
        XCTAssertEqual(clone.status(checking: false, check: unsafe).text, "1 commit not pushed (main) · Stashed changes")
        XCTAssertEqual(item("clone", blocked: "Working").status(checking: false, check: nil).text, "Working")
        XCTAssertEqual(item("build").status(checking: false, check: nil).text, "Deletable")
    }
}
