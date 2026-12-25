import XCTest
@testable import LoftKit

/// A PR that changed `.github/workflows/` or `.github/actions/` (#701): the `pr_workflows` item and the PR's `changes_workflows`.
final class WorkflowWarningTests: XCTestCase {
    private func item(_ json: String) throws -> NeedsYouItem {
        try JSONCoding.decoder.decode(NeedsYouItem.self, from: Data(json.utf8))
    }

    func testAPrWorkflowsItemWarnsAndOpensThePR() throws {
        let i = try item(FixtureNeedsYou.prWorkflows)
        XCTAssertTrue(i.changesWorkflows)
        XCTAssertEqual(i.openAction?.target?.url, "https://github.com/octo/loft/pull/214/files")
        XCTAssertFalse(try item(FixtureNeedsYou.backupFailed).changesWorkflows)
    }

    func testAPrWorkflowsItemIsNotFoldedIntoItsProject() throws {
        let warn = try item(FixtureNeedsYou.prWorkflows)
        var ready = warn
        ready.type = "pr_ready"
        XCTAssertEqual(NeedsYouSection.build([ready]).map(\.id), ["project:loft"], "a plain PR item still groups")
        XCTAssertEqual(NeedsYouSection.build([warn]).map(\.id), [warn.id], "the warning stays on its own")
    }

    /// A push that changed workflows on a branch with no PR (#708) gets the same warning, on its own.
    func testAPushWorkflowsItemWarnsAndOpensTheCommit() throws {
        let i = try item(FixtureNeedsYou.pushWorkflows)
        XCTAssertTrue(i.changesWorkflows)
        XCTAssertFalse(i.isPullRequest)
        XCTAssertEqual(i.workflowWarning, WorkflowWarning.pushText)
        XCTAssertEqual(try item(FixtureNeedsYou.prWorkflows).workflowWarning, WorkflowWarning.text)
        XCTAssertEqual(i.openAction?.target?.url, "https://github.com/octo/web/commit/9f1c2ab")
        XCTAssertEqual(NeedsYouSection.build([i]).map(\.id), [i.id])
    }

    func testThePRCardWarnsForAnOpenPRThatChangedWorkflows() throws {
        func pr(_ json: String) throws -> PullRequest {
            try JSONCoding.decoder.decode(PullRequest.self, from: Data("""
                {"id": "p", "agent_id": "a", "slug": "o/r", "number": 1, "url": "u", "title": "t", \(json)}
                """.utf8))
        }
        XCTAssertTrue(try pr(#""state": "open", "changes_workflows": true"#).showsWorkflowWarning)
        XCTAssertFalse(try pr(#""state": "merged", "changes_workflows": true"#).showsWorkflowWarning)
        XCTAssertFalse(try pr(#""state": "open", "changes_workflows": false"#).showsWorkflowWarning)
        XCTAssertFalse(try pr(#""state": "open", "changes_workflows": null"#).showsWorkflowWarning, "its files aren't read yet")
        XCTAssertFalse(try pr(#""state": "open""#).showsWorkflowWarning, "an older server sends none")
    }
}
