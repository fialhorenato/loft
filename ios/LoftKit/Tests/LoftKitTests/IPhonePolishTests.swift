import XCTest
@testable import LoftKit

/// #1042: the next wake-up counts the agent's own wakes, the LoftFlow card names its project and Lead, an allowed
/// probe or watch command reads as Allowed, and the agent's JSON carries its wakes and allowed commands.
final class IPhonePolishTests: XCTestCase {
    private let now = Date(timeIntervalSince1970: 1_800_000_000)

    private func agent(interval: Int = 30, next: TimeInterval? = 12 * 60, wakes: [(TimeInterval, Bool?)] = []) -> Agent {
        var a = Agent(id: "qa", name: "QA", status: "idle")
        a.intervalMinutes = interval
        a.nextRunAt = next.map { now.addingTimeInterval($0) }
        a.wakes = wakes.enumerated().map { AgentWake(id: "w\($0.offset)", at: now.addingTimeInterval($0.element.0), enabled: $0.element.1) }
        return a
    }

    func testNextWakeIsTheEarliestOfTheHeartbeatAndItsOwnWakes() {
        XCTAssertEqual(AgentHeader.nextWakeAt(agent(wakes: [(5 * 60, nil)])), now.addingTimeInterval(5 * 60), "its own wake comes first")
        XCTAssertEqual(AgentHeader.nextWakeAt(agent(wakes: [(60 * 60, true)])), now.addingTimeInterval(12 * 60), "the heartbeat comes first")
        XCTAssertEqual(AgentHeader.nextWakeAt(agent(next: nil, wakes: [(60 * 60, nil)])), now.addingTimeInterval(60 * 60), "no heartbeat time yet")
        XCTAssertEqual(AgentHeader.nextWakeAt(agent(wakes: [(5 * 60, false)])), now.addingTimeInterval(12 * 60), "a wake turned off doesn't count")
        XCTAssertNil(AgentHeader.nextWakeAt(agent(interval: 0, wakes: [(5 * 60, nil)])), "the heartbeat off holds its own wakes too")
        XCTAssertNil(AgentHeader.nextWakeAt(agent(next: nil)))
    }

    func testTheAgentDecodesItsWakesAndAllowedCommands() throws {
        let a = try JSONCoding.decoder.decode(Agent.self, from: Data("""
            {"id": "qa", "name": "QA", "status": "idle",
             "wakes": [{"id": "w1", "at": "2026-12-08T10:00:00Z", "reason": "CI", "created_at": "2026-12-08T09:00:00Z", "enabled": false, "watch": null}],
             "heartbeat": {"probes": [], "approved_commands": ["gh pr checks 619"]}}
            """.utf8))
        XCTAssertEqual(a.wakes?.map(\.id), ["w1"])
        XCTAssertEqual(a.wakes?.first?.enabled, false)
        XCTAssertEqual(a.heartbeat?.approvedCommands, ["gh pr checks 619"])
        let old = try JSONCoding.decoder.decode(Agent.self, from: Data(#"{"id": "qa", "name": "QA", "status": "idle"}"#.utf8))
        XCTAssertNil(old.wakes)
        XCTAssertNil(old.heartbeat)
    }

    private func item(_ type: String, agent: String? = "Loft Lead", project: String? = "loft") -> NeedsYouItem {
        NeedsYouItem(id: "\(type):1", type: type, urgency: 2, agent: agent.map { .init(id: "l", name: $0) }, taskId: nil, title: "Add a Security step",
                     reason: "", text: "", createdAt: nil, ageSeconds: 0, links: [], actions: [], project: project, pr: nil)
    }

    func testTheLoftFlowCardNamesItsLeadAndProject() {
        XCTAssertEqual(item("loftflow").proposedBy, "Proposed by Loft Lead for loft")
        XCTAssertEqual(item("loftflow", project: nil).proposedBy, "Proposed by Loft Lead")
        XCTAssertEqual(item("loftflow", agent: nil).proposedBy, "Proposed by the Lead for loft")
        XCTAssertNil(item("permission").proposedBy, "only a LoftFlow proposal")
    }

    private func probe(_ status: String, tool: String = "Probe") -> PermissionRequest {
        PermissionRequest(id: "p", agentId: "a", source: "prompt", toolName: tool, input: ["command": "gh pr checks 619"], reason: nil, rule: "",
                          status: status, createdAt: now)
    }

    func testAnAllowedProbeOrWatchIsRemembered() {
        XCTAssertTrue(probe("allowed_once").isRememberedAllow)
        XCTAssertTrue(probe("allowed_always").isRememberedAllow)
        XCTAssertFalse(probe("pending").isRememberedAllow)
        XCTAssertFalse(probe("denied").isRememberedAllow)
        XCTAssertFalse(probe("allowed_once", tool: "Bash").isRememberedAllow, "a Bash command allowed once isn't remembered")
    }
}
