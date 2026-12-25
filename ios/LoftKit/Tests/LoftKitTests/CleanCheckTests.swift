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

    func testAMainCloneFoundUnsafeSaysWhyUnderItsKeptStatus() {
        let main = item("clone", label: "main clone of loft", opens: true, toCheck: true)
        let worktrees = GitCheck(state: "unsafe", lines: ["Has worktrees: delete them first"])
        XCTAssertEqual(main.afterCheck(worktrees).status(checking: false, check: worktrees).text, "Kept: main clone of loft")
        XCTAssertFalse(main.afterCheck(worktrees).statusShowsCheck, "the reason goes on the check's line")
        XCTAssertFalse(main.statusShowsCheck, "so does Checking git…")
        XCTAssertTrue(main.afterCheck(safe).statusShowsCheck, "Deletable · checked says it once")
        XCTAssertTrue(item("clone", toCheck: true).statusShowsCheck)
        XCTAssertFalse(item("clone").statusShowsCheck, "an older Mac's preview check is shown under the status")
    }

    func testTheDeleteCommandShowsOnlyOnceTheRowMayBeTicked() {
        let clone = item("clone", toCheck: true)
        XCTAssertEqual(clone.shownCommand(after: nil), "", "still checking")
        XCTAssertEqual(clone.shownCommand(after: unsafe), "")
        XCTAssertEqual(clone.shownCommand(after: safe), "rm -rf /w/a/x")
        XCTAssertEqual(item("build").shownCommand(after: nil), "rm -rf /w/a/x")
    }

    func testDeleteSelectedTakesOnlyTheTickedRowsShownAndTheirOpenedFolders() {
        func row(_ rel: String) -> CleanItem {
            CleanItem(agent: "a", path: "/w/a/\(rel)", rel: rel, name: rel, kind: "folder", bytes: 1, changed: Date(), command: "",
                      label: "", note: "", warning: "", ticked: false, blocked: "", opens: true)
        }
        let (shown, hidden) = (row("loft"), row("old"))
        let inside: [String: [CleanItem]?] = ["/w/a/loft": [row("loft/backend")], "/w/a/loft/backend": [row("loft/backend/target")], "/w/a/old": [row("old/x")]]
        let ticked: Set = ["/w/a/loft", "/w/a/loft/backend/target", "/w/a/old", "/w/a/old/x"]
        XCTAssertEqual(CleanItem.chosen(shown: [shown], inside: inside, ticked: ticked).map(\.rel), ["loft", "loft/backend/target"],
                       "a row a filter hides, and what is opened inside it, stay")
        XCTAssertEqual(CleanItem.chosen(shown: [shown, hidden], inside: ["/w/a/loft": nil], ticked: ticked).map(\.rel), ["loft", "old"],
                       "a folder still loading adds nothing")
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
