import XCTest
@testable import LoftKit

/// The Mac list shows a permission's command in place of its reason; the reason goes above it (#1003), so a probe's
/// row says that Allow remembers the command.
final class NeedsYouReasonTests: XCTestCase {
    private func item(_ type: String, reason: String, text: String) -> NeedsYouItem {
        NeedsYouItem(id: "permission:p", type: type, urgency: 3, agent: .init(id: "a", name: "Dev"), taskId: nil, title: "Dev wants to use Probe",
                     reason: reason, text: text, createdAt: nil, ageSeconds: 0, links: [], actions: [], project: nil, pr: nil)
    }

    func testAPermissionWithACommandShowsItsReasonAboveIt() {
        let r = "Allow remembers this exact command for Dev; remove it from its Allowed commands."
        XCTAssertEqual(item("permission", reason: r, text: "$ gh pr checks 1").reasonAboveText([]), r)
    }

    func testNothingMoreWhenTheReasonIsAlreadyShownOrThereIsNone() {
        XCTAssertNil(item("permission", reason: "Waiting.", text: "").reasonAboveText([]), "no command: the reason is the row's text")
        XCTAssertNil(item("permission", reason: "", text: "$ ls").reasonAboveText([]))
        XCTAssertNil(item("review", reason: "Ready to review", text: "PR #1").reasonAboveText([]), "only permissions")
        let questions = PermissionRequest(id: "p", agentId: "a", source: "questions", toolName: "AskUserQuestion", input: nil, reason: nil, rule: "", status: "pending", createdAt: Date())
        XCTAssertNil(item("permission", reason: "Answer them in the chat.", text: "Which store?").reasonAboveText([questions]), "questions, as on the iPhone")
    }
}
