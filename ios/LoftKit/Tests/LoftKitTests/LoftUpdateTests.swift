import XCTest
@testable import LoftKit

/// Settings → Updates on the Mac (#1044): `GET /api/update` and the same text as the web's lib/updateFrom.ts.
final class LoftUpdateTests: XCTestCase {
    func testDecodesTheServersStatusAndIgnoresFieldsItDoesntKnow() throws {
        let json = #"""
        {"phase":"available","current":"f576364","branch":"develop","latest":"9c1e2a7","latest_sha":"9c1e2a7b4d","subject":"Fix it",
         "asks":true,"default_branch":"main","running_agents":1,"error":null,"why":null,"since":null,
         "before_restart":{"what":"runs","since":"2026-12-08T10:00:00Z"},"step":"building"}
        """#
        let s = try JSONCoding.decoder.decode(LoftUpdate.self, from: Data(json.utf8))
        XCTAssertEqual(s.latestSha, "9c1e2a7b4d")
        XCTAssertEqual(s.defaultBranch, "main")
        XCTAssertEqual(s.runningAgents, 1)
        XCTAssertEqual(s.beforeRestart?.what, "runs")
    }

    func testAnOlderServersStatusDecodesWithoutTheNewerFields() throws {
        let json = #"{"phase":"up_to_date","current":"abc1234","latest":null,"running_agents":0,"error":null,"why":null}"#
        let s = try JSONCoding.decoder.decode(LoftUpdate.self, from: Data(json.utf8))
        XCTAssertNil(s.branch)
        XCTAssertEqual(s.runningOn, "runs abc1234")
    }

    func testEachPhaseReadsAsOnTheWeb() {
        func view(_ phase: String) -> (LoftUpdate.Tone, String, String)? {
            FixtureAPI.update(phase).view.map { ($0.tone, $0.label, $0.title) }
        }
        XCTAssertEqual(view("up_to_date")?.1, "up to date")
        XCTAssertEqual(view("up_to_date")?.2, "Running f576364 from main, the latest commit.")
        XCTAssertEqual(view("waiting")?.2, "9c1e2a7 from main is available. Installs once 2 agents finish.")
        XCTAssertEqual(view("available")?.1, "update available")
        XCTAssertEqual(view("available")?.2,
                       "9c1e2a7 from develop is available: Mac app: update status in Settings. It installs only when you click Update to 9c1e2a7.")
        XCTAssertEqual(view("updating")?.2, "Building 9c1e2a7 from main; loft restarts when done.")
        XCTAssertEqual(view("restart")?.1, "restart to update")
        XCTAssertEqual(view("error")?.0, .bad)
        XCTAssertEqual(view("error")?.1, "update failed")
        XCTAssertEqual(view("blocked")?.1, "can't update")
        XCTAssertNil(view("disabled"))
        XCTAssertNil(view("something_newer"))
    }

    func testRunningOnNamesTheBranchAndCommit() {
        XCTAssertEqual(FixtureAPI.update("up_to_date").runningOn, "follows main · runs f576364")
    }

    func testRestartIsOffWhileAgentsRunOrOneIsUnderWay() {
        var s = FixtureAPI.update("restart")
        XCTAssertFalse(s.restartDisabled(busy: false))
        XCTAssertTrue(s.restartDisabled(busy: true))
        s.why = "restart failed: no binary"
        XCTAssertTrue(s.restartDisabled(busy: true), "a failed one is off again while the next is under way")
        s.runningAgents = 1
        XCTAssertTrue(s.restartDisabled(busy: false))
    }

    func testOnlyAPollAfterTheRequestEndsRestartingEvenWhenTheFailureRepeats() {
        let sentAt = Date(timeIntervalSince1970: 1000)
        let later = sentAt.addingTimeInterval(3)
        let pending = FixtureAPI.update("restart")
        XCTAssertFalse(pending.endsSent(after: pending, sentAt: sentAt, readAt: later), "still on its way: Restarting… stays")
        var failed = pending
        failed.why = "restart failed: no binary"
        XCTAssertTrue(failed.endsSent(after: pending, sentAt: sentAt, readAt: later), "the first failure changes the status")
        for attempt in 1...2 {
            // Sent again: Restart stays off until a poll, so a double click in the ~300 ms before the exec sends nothing.
            XCTAssertTrue(failed.restartDisabled(busy: true), "attempt \(attempt): off until the next poll")
            // That poll reads the same why as before the click: it still ends Restarting… (#1093).
            XCTAssertTrue(failed.endsSent(after: failed, sentAt: sentAt, readAt: later), "attempt \(attempt): the repeated failure ends it")
            XCTAssertFalse(failed.restartDisabled(busy: false), "attempt \(attempt): Restart usable")
        }
        XCTAssertTrue(failed.restartFailed)
        XCTAssertFalse(pending.restartFailed)
    }

    func testAReadInFlightAtTheClickOrRightAfterTheRequestDoesNotEndRestarting() {
        let sentAt = Date(timeIntervalSince1970: 1000)
        var failed = FixtureAPI.update("restart")
        failed.why = "restart failed: no binary"
        // Began before the click, answered after the POST returned: it holds the status from before the exec ran.
        XCTAssertFalse(failed.endsSent(after: failed, sentAt: sentAt, readAt: sentAt.addingTimeInterval(-0.5)))
        // Began in the ~300 ms between the POST's answer and the exec failing.
        XCTAssertFalse(failed.endsSent(after: failed, sentAt: sentAt, readAt: sentAt.addingTimeInterval(0.3)))
        // Even a changed status doesn't count from such a read.
        XCTAssertFalse(failed.endsSent(after: FixtureAPI.update("restart"), sentAt: sentAt, readAt: sentAt))
        XCTAssertTrue(failed.endsSent(after: failed, sentAt: sentAt, readAt: sentAt.addingTimeInterval(1)))
    }

    func testOnlyTheFailureItselfIsInFailureInk() {
        var s = FixtureAPI.update("restart")
        s.why = "restart failed: No such file or directory (os error 2)"
        XCTAssertTrue(s.restartNoteFails, "the caption is the server's restart failed reason")
        s.runningAgents = 1
        XCTAssertEqual(s.restartNote, "Restart is off while 1 agent runs.")
        XCTAssertFalse(s.restartNoteFails, "the agents note stays secondary ink after a failure")
        XCTAssertFalse(FixtureAPI.update("restart").restartNoteFails)
    }

    func testAHeldRestartSaysWhatItWaitsFor() {
        var s = FixtureAPI.update("restart")
        XCTAssertNil(s.held)
        s.beforeRestart = .init(what: "runs")
        s.runningAgents = 1
        XCTAssertEqual(s.held, "Waiting for 1 run to finish before restarting")
        s.beforeRestart = .init(what: "clean")
        XCTAssertEqual(s.held, "Waiting for a clean before the restart")
    }

    func testRestartNoteSaysWhyRestartIsOffOrFailed() {
        var s = FixtureAPI.update("restart")
        XCTAssertEqual(s.restartNote, "A newer build is on disk than the one running.")
        s.runningAgents = 1
        XCTAssertEqual(s.restartNote, "Restart is off while 1 agent runs.")
        s.runningAgents = 2
        XCTAssertEqual(s.restartNote, "Restart is off while 2 agents run.")
        (s.runningAgents, s.why) = (0, "restart failed: no binary")
        XCTAssertEqual(s.restartNote, "restart failed: no binary")
        (s.runningAgents, s.beforeRestart) = (2, .init(what: "runs"))
        XCTAssertNil(s.restartNote, "held says it alone")
        XCTAssertNil(FixtureAPI.update("blocked").restartNote)
    }

    func testStaysOnABranchThatAsksOnlyWithUpdateFromEmpty() {
        let s = FixtureAPI.update("available")
        XCTAssertEqual(s.staysOn(" "), "Loft stays on develop: pick main to go back. Each new commit on develop waits for your click.")
        XCTAssertNil(s.staysOn("main"))
        XCTAssertNil(FixtureAPI.update("up_to_date").staysOn(""))
    }

    func testOnlyAnotherBranchSwitches() {
        XCTAssertTrue(LoftUpdate.switches("develop", following: "main"))
        XCTAssertFalse(LoftUpdate.switches(" main ", following: "main"))
        XCTAssertFalse(LoftUpdate.switches("", following: "main"))
    }

    func testUpdateToInstallsOnlyTheCommitOffered() async throws {
        let api = FixtureAPI()
        api.updateStatus = FixtureAPI.update("available")
        do {
            try await api.installUpdate(sha: "0000000")
            XCTFail("an old sha installed")
        } catch {
            XCTAssertEqual(APIError.from(error).title, "The branch moved on: Loft now offers 9c1e2a7.")
        }
        try await api.installUpdate(sha: "9c1e2a7b4d5e6f708192a3b4c5d6e7f8091a2b3c")
        let s = try await api.update()
        XCTAssertEqual(s.phase, "updating")
    }

    @MainActor func testABranchOriginDoesntHaveIsRefusedAndNotSaved() async throws {
        let api = FixtureAPI()
        do {
            _ = try await api.putServerSettings(["update_from": "nope"])
            XCTFail("saved")
        } catch {
            XCTAssertEqual(APIError.from(error).title, "There's no branch nope on origin.")
        }
        let settings = try await api.serverSettings()
        XCTAssertEqual(settings["update_from"]?.stringValue, "")
        _ = try await api.putServerSettings(["update_from": "develop"])
        let saved = try await api.serverSettings()
        XCTAssertEqual(saved["update_from"]?.stringValue, "develop")
    }
}
