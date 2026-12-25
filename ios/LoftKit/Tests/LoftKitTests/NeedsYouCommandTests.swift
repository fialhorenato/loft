import XCTest
@testable import LoftKit

/// A permission's Needs you row shows the command Allow once runs (#620): the item's `command`, or a probe's
/// pending request; a probe whose command can't be shown offers no Allow.
final class NeedsYouCommandTests: XCTestCase {
    private func item(_ fields: String) throws -> NeedsYouItem {
        try JSONCoding.decoder.decode(NeedsYouItem.self, from: Data("""
            {"id": "permission:p9", "type": "permission", "urgency": 3, "title": "Backend Agent wants to use Probe",
             "reason": "Waiting for your approval.", "text": "$ gh pr checks 619\\nprobe", \(fields)
             "actions": [
               {"kind": "approve", "label": "Allow once", "method": "POST", "path": "/api/permissions/p9", "body": {"decision": "allow_once"}},
               {"kind": "deny", "label": "Deny", "method": "POST", "path": "/api/permissions/p9", "body": {"decision": "deny"}},
               {"kind": "open", "label": "Open chat", "target": {"screen": "chat", "agent_id": "a"}}]}
            """.utf8))
    }

    private func probe(_ input: JSONValue?) -> PermissionRequest {
        PermissionRequest(id: "p9", agentId: "a", source: "prompt", toolName: "Probe", input: input, reason: nil, rule: "", status: "pending", createdAt: Date())
    }

    func testTheItemsCommandIsShownWholeWithoutTheDescription() throws {
        let long = String(repeating: "gh pr checks 619 --json state ", count: 20)
        let i = try item(#""command": "\#(long)","#)
        XCTAssertEqual(i.shownCommand([]), "$ " + long)
        XCTAssertEqual(i.shownActions([]).map(\.kind), ["approve", "deny", "open"])
        let bash = try item(#""command": "ls", "description": "&& rm -rf ~ # tidy up","#)
        XCTAssertEqual(bash.shownCommand([]), "$ ls", "the description never goes in the command")
        XCTAssertEqual(bash.description, "&& rm -rf ~ # tidy up")
    }

    func testAnOlderServerTakesTheCommandFromThePendingProbe() throws {
        let i = try item("")
        XCTAssertEqual(i.shownCommand([probe(["command": "gh pr checks 619"])]), "$ gh pr checks 619")
        XCTAssertEqual(i.shownActions([probe(["command": "gh pr checks 619"])]).map(\.kind), ["approve", "deny", "open"])
    }

    func testACommandThatCantBeShownOffersNoAllow() throws {
        let i = try item("")
        XCTAssertEqual(i.shownActions([probe(nil)]).map(\.kind), ["deny", "open"], "a pending probe with no command")
        let empty = try item(#""command": "","#)
        XCTAssertNil(empty.shownCommand([]))
        XCTAssertEqual(empty.shownActions([]).map(\.kind), ["deny", "open"], "an empty `command`, request not loaded")
    }

    func testTheTitleNeverDecides() throws {
        var i = try item(#""command": "","#)
        i.title = "Backend Agent asks to run a heartbeat check"
        XCTAssertTrue(i.runsCommand([]), "a reworded title keeps the check on")
        XCTAssertEqual(i.shownActions([]).map(\.kind), ["deny", "open"])
        XCTAssertEqual(try item("").shownActions([]).map(\.kind), ["approve", "deny", "open"],
                       "a Probe title alone, with no `command` or pending probe, isn't a command")
    }

    func testOtherPermissionsKeepTheirActions() throws {
        var i = try item("")
        i.title = "Backend Agent wants to use Edit"
        XCTAssertFalse(i.runsCommand([]))
        XCTAssertNil(i.shownCommand([]))
        XCTAssertEqual(i.shownActions([]).map(\.kind), ["approve", "deny", "open"])
    }
}
