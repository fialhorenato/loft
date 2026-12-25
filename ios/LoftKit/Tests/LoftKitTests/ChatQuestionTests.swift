import XCTest
@testable import LoftKit

/// An agent's `ask_user` question (spec #803): its answers as buttons, answered by the user's next message.
final class ChatQuestionTests: XCTestCase {
    private let asked = #"{"id":40,"agent_id":"plan","run_id":"r1","role":"assistant","kind":"text","content":"Publish these 3 tickets?","meta":{"question":{"options":[{"label":"Publish","recommended":true},{"label":"Change something","recommended":false}],"answered":false}},"created_at":"2026-12-01T12:00:00+00:00"}"#

    private func question(answered: Bool = false) throws -> ChatMessage {
        let json = answered ? asked.replacingOccurrences(of: #""answered":false"#, with: #""answered":true"#) : asked
        return try JSONCoding.decoder.decode(ChatMessage.self, from: Data(json.utf8))
    }

    private func msg(_ id: Int64, _ role: String, _ content: String, kind: String = "text", meta: JSONValue? = nil) -> ChatMessage {
        ChatMessage(id: id, agentId: "plan", runId: nil, role: role, kind: kind, content: content, meta: meta, createdAt: .now)
    }

    func testDecodesTheQuestionFromTheServer() throws {
        let q = try XCTUnwrap(try question().question)
        XCTAssertEqual(q, ChatQuestion(options: [.init(label: "Publish", recommended: true), .init(label: "Change something")], answered: false))
        XCTAssertEqual(try question(answered: true).question?.answered, true)
    }

    func testOtherMessagesHaveNoQuestion() {
        XCTAssertNil(msg(1, "assistant", "Hi").question)
        XCTAssertNil(msg(1, "assistant", "Q?", meta: ["question": ["options": .array([["label": "Only one"]])]]).question, "fewer than 2 answers")
        XCTAssertNil(msg(1, "assistant", "Q?", meta: ["question": "nonsense"]).question)
        XCTAssertEqual(msg(1, "assistant", "Q?", meta: ["question": ["options": .array([["label": "A"], ["label": "B"]])]]).question,
                       ChatQuestion(options: [.init(label: "A"), .init(label: "B")]), "recommended and answered default to false")
    }

    func testOpenUntilTheUserWrites() throws {
        let q = try question()
        let s = ChatQuestion.state(of: q, in: [msg(39, "user", "Plan it"), q, msg(41, "assistant", "Waiting", kind: "text")])
        XCTAssertFalse(s.answered)
        XCTAssertNil(s.chosen)
        let fromAgent = msg(42, "user", "Publish", meta: ["from_agent": ["id": "qa", "name": "QA"]])
        XCTAssertFalse(ChatQuestion.state(of: q, in: [q, fromAgent]).answered, "another agent's message doesn't answer it")
    }

    func testATappedAnswerIsMarkedChosen() throws {
        let q = try question()
        let s = ChatQuestion.state(of: q, in: [q, msg(41, "user", " publish "), msg(42, "user", "Change something")])
        XCTAssertTrue(s.answered, "answered before the server's update arrives")
        XCTAssertEqual(s.chosen, "Publish", "the first reply, matched to its label")
    }

    func testATypedAnswerDisablesTheButtonsWithNoneChosen() throws {
        let q = try question()
        let s = ChatQuestion.state(of: q, in: [q, msg(41, "user", "Drop the second ticket")])
        XCTAssertTrue(s.answered)
        XCTAssertNil(s.chosen)
        XCTAssertTrue(ChatQuestion.state(of: try question(answered: true), in: []).answered, "the server's flag, with the reply not loaded")
    }

    func testAReplyTakenBackOrForOtherAgentsIsNotTheAnswer() throws {
        let q = try question()
        let cancelled = msg(41, "user", "Publish", meta: ["cancelled": true])
        let forDev = msg(42, "user", "@Dev look", meta: ["mentions_only": true])
        XCTAssertFalse(ChatQuestion.state(of: q, in: [q, cancelled, forDev]).answered)
        let s = ChatQuestion.state(of: q, in: [q, cancelled, forDev, msg(43, "user", "Change something")])
        XCTAssertTrue(s.answered)
        XCTAssertEqual(s.chosen, "Change something")
    }

    func testAReplyInTheOutboxHoldsTheButtonsUntilItIsDropped() throws {
        let q = try question()
        let sending = PendingMessage(id: "c1", agentId: "a", text: "Publish", createdAt: Date())
        let s = ChatQuestion.state(of: q, in: [q], pending: [sending])
        XCTAssertTrue(s.answered, "disabled while the tap is on its way")
        XCTAssertEqual(s.chosen, "Publish")
        XCTAssertFalse(ChatQuestion.state(of: q, in: [q], pending: []).answered, "cancelled or dropped unsent: open again")
    }
}
