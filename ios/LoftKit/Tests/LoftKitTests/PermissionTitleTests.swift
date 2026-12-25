import XCTest
@testable import LoftKit

/// A watch's or probe's permission carries Loft's title, which the approval card shows as is (#1002).
final class PermissionTitleTests: XCTestCase {
    private func decode(_ extra: String) throws -> PermissionRequest {
        try JSONCoding.decoder.decode(PermissionRequest.self, from: Data("""
            {"id": "p1", "agent_id": "a", "source": "prompt", "tool_name": "Probe", "input": {"command": "gh pr checks 619"},
             "reason": "", "rule": "", "status": "pending", "created_at": "2026-12-08T10:00:00Z"\(extra)}
            """.utf8))
    }

    func testAWatchCarriesLoftsTitle() throws {
        XCTAssertEqual(try decode(#", "title": "Dev wants to watch a command""#).title, "Dev wants to watch a command")
    }

    func testOthersHaveNone() throws {
        XCTAssertNil(try decode("").title)
    }

    func testTheApprovalCardShowsLoftsTitleElseWhoNeedsApproval() throws {
        XCTAssertEqual(try decode(#", "title": "Dev wants to watch a command""#).cardTitle(agentName: "Dev"), "Dev wants to watch a command")
        XCTAssertEqual(try decode("").cardTitle(agentName: "Dev"), "Dev needs approval")
        XCTAssertEqual(try decode("").cardTitle(agentName: nil), "An agent needs approval")
    }
}
