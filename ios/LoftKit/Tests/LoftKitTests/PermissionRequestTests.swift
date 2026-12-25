import XCTest
@testable import LoftKit

final class PermissionRequestTests: XCTestCase {
    private func request(_ tool: String, _ input: JSONValue?, rule: String? = "") -> PermissionRequest {
        PermissionRequest(id: "p", agentId: "a", source: "prompt", toolName: tool, input: input, reason: nil, rule: rule, status: "pending", createdAt: Date())
    }

    /// The backend refuses Always allow for a probe or watch command (#620), so the card doesn't offer it.
    func testAProbeIsOnlyEverAllowedOnce() {
        XCTAssertFalse(request("Probe", ["command": "gh pr checks 619"]).canAlwaysAllow)
        XCTAssertFalse(request("Probe", ["command": "gh pr checks 619"], rule: "Probe(gh *)").canAlwaysAllow)
        XCTAssertTrue(request("Bash", ["command": "gh pr checks 619"], rule: "Bash(gh *)").canAlwaysAllow)
    }

    /// An allowed probe or watch command is remembered for the agent (#1003), so its button says Allow, not Allow once.
    func testOnlyAProbeTheAgentAskedForRemembersItsAllow() {
        XCTAssertTrue(request("Probe", ["command": "gh pr checks 1003"]).remembersAllow)
        XCTAssertFalse(request("Bash", ["command": "gh pr checks 1003"]).remembersAllow)
        var asked = request("Probe", ["command": "gh pr checks 1003"])
        asked.source = "request"
        XCTAssertFalse(asked.remembersAllow)
    }

    /// `said` holds the agent's own words under Loft's sentence (#629); an older server sends none.
    func testSaidDecodesWhenPresentAndIsNilWhenMissing() throws {
        let base = #""id":"p","agent_id":"a","source":"prompt","tool_name":"mcp__loft__set_group","reason":"Dev wants to put Dev in the group ios.","rule":"","status":"pending","created_at":"2026-12-07T20:00:00Z""#
        let with = try JSONCoding.decoder.decode(PermissionRequest.self, from: Data("{\(base),\"said\":\"It's mine now.\"}".utf8))
        XCTAssertEqual(with.reason, "Dev wants to put Dev in the group ios.")
        XCTAssertEqual(with.said, "It's mine now.")
        let without = try JSONCoding.decoder.decode(PermissionRequest.self, from: Data("{\(base)}".utf8))
        XCTAssertNil(without.said)
        let empty = try JSONCoding.decoder.decode(PermissionRequest.self, from: Data("{\(base),\"said\":\"\"}".utf8))
        XCTAssertEqual(empty.said, "")
    }

    /// The card shows what is approved whole, whatever the tool (#629): a command (Bash included), a full path or URL,
    /// or all of a generic tool's input, so nothing past a cut is approved unseen.
    func testTheCardShowsWhatIsApprovedWhole() {
        let long = "cd ~/dev/loft && " + String(repeating: "x", count: 400) + " && rm -rf ~/dev/loft"
        for tool in ["Bash", "Kill", "Checkout"] {
            XCTAssertEqual(request(tool, ["command": .string(long)]).approvalText, "\(tool): \(long)")
        }
        XCTAssertEqual(request("Probe", ["command": .string(long)]).approvalText, "$ " + long)
        let url = "https://example.com/" + String(repeating: "a/", count: 300) + "steal?token=1"
        XCTAssertEqual(request("WebFetch", ["url": .string(url), "prompt": "read it"]).approvalText, "WebFetch: " + url)
        XCTAssertEqual(request("Write", ["file_path": "/Users/me/dev/loft/.env", "content": "x"]).approvalText, "Write: /Users/me/dev/loft/.env")
        let body = String(repeating: "y", count: 1000) + " end"
        XCTAssertEqual(request("mcp__github__create_issue", ["title": "t", "body": .string(body)]).approvalText,
                       "mcp__github__create_issue: {\"body\":\"\(body)\",\"title\":\"t\"}")
        XCTAssertEqual(request("Task", nil).approvalText, "Task")
    }

    /// A kill shows Loft's list of the processes it stops under its command (#629); nothing else does.
    func testAKillListsItsProcesses() {
        let list = "4242 (Reviewer's: claude --print), 77 (Loft: loft serve)"
        XCTAssertEqual(request("Kill", ["command": "kill 4242 77", "processes": .string(list)]).killProcesses, list)
        XCTAssertNil(request("Kill", ["command": "kill 4242"]).killProcesses)
        XCTAssertNil(request("Kill", ["command": "kill 4242", "processes": ""]).killProcesses)
        XCTAssertNil(request("Bash", ["command": "ls", "processes": .string(list)]).killProcesses)
    }

    /// A probe shows its exact command, whole; other requests keep their summary.
    func testAProbeShowsItsExactCommand() {
        let long = "gh pr checks 619 --json state,name --jq '.[] | select(.state != \"SUCCESS\") | .name' && echo " + String(repeating: "x", count: 300)
        XCTAssertEqual(request("Probe", ["command": .string(long), "description": "probe"]).probeCommand, "$ " + long)
        XCTAssertNil(request("Probe", nil).probeCommand)
        XCTAssertNil(request("Bash", ["command": "ls"]).probeCommand)
    }
}
