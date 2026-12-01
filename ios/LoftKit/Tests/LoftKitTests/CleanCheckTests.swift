import XCTest
@testable import LoftKit

/// Clean lists clones without git and checks each one after (#786).
final class CleanCheckTests: XCTestCase {
    private func item(_ kind: String, label: String = "", blocked: String = "", opens: Bool = false) -> CleanItem {
        CleanItem(agent: "a", path: "/w/a/x", rel: "x", name: "x", kind: kind, bytes: 1, changed: Date(), command: "rm -rf /w/a/x",
                  label: label, note: "", warning: "", ticked: false, blocked: blocked, opens: opens)
    }

    func testAClonesAndWorktreesAreCheckedOnOpenUnlessLocked() {
        XCTAssertTrue(item("clone").checksOnOpen)
        XCTAssertTrue(item("worktree").checksOnOpen)
        XCTAssertFalse(item("clone", blocked: "Working").checksOnOpen)
        XCTAssertFalse(item("clone", label: "main clone of loft", opens: true).checksOnOpen, "a kept main clone isn't checked")
        XCTAssertFalse(item("build").checksOnOpen)
    }

    func testACloneIsTickableOnlyOnceItsCheckSaidSafe() {
        let clone = item("clone")
        XCTAssertFalse(clone.tickable(after: nil), "still checking")
        XCTAssertFalse(clone.tickable(after: GitCheck(state: "unsafe", lines: ["1 commit not pushed (main)"])))
        XCTAssertFalse(clone.tickable(after: GitCheck(state: "unknown", lines: ["Can't check: unusual git config"])))
        XCTAssertTrue(clone.tickable(after: GitCheck(state: "safe", lines: ["Clean, all pushed: safe to delete"])))
        XCTAssertTrue(item("build").tickable(after: nil), "anything else needs no check")
        XCTAssertFalse(item("build", blocked: "Working").tickable(after: nil))
    }
}
