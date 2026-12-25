import XCTest
@testable import LoftKit

@MainActor
final class RestartWaitTests: XCTestCase {
    struct Offline: Error {}

    /// Polls fail while Loft is down; the first one that answers ends the wait.
    func testEndsAtTheFirstAnswerAfterFailedPolls() async {
        var polls = 0
        let back = await waitForRestart(tries: 10, every: .milliseconds(1)) {
            polls += 1
            if polls < 3 { throw Offline() }
            return []
        }
        XCTAssertTrue(back)
        XCTAssertEqual(polls, 3)
    }

    func testKeepsWaitingWhileASettingStillNeedsARestart() async {
        var polls = 0
        let back = await waitForRestart(tries: 10, every: .milliseconds(1)) {
            polls += 1
            return polls < 4 ? ["projects_dir"] : []
        }
        XCTAssertTrue(back)
        XCTAssertEqual(polls, 4)
    }

    func testGivesUpAfterItsTries() async {
        var polls = 0
        let back = await waitForRestart(tries: 3, every: .milliseconds(1)) { polls += 1; throw Offline() }
        XCTAssertFalse(back)
        XCTAssertEqual(polls, 3)
    }
}
