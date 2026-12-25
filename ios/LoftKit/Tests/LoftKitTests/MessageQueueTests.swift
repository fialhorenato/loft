import XCTest
@testable import LoftKit

/// A typed message's queue mark (#668): queued while the agent holds it, cancelled once the user took it back.
final class MessageQueueTests: XCTestCase {
    private func msg(_ id: Int64 = 7, content: String = "Add a dark mode toggle", meta: JSONValue? = nil) -> ChatMessage {
        ChatMessage(id: id, agentId: "dev", runId: nil, role: "user", kind: "text", content: content, meta: meta, createdAt: .now)
    }

    private func agent(queued: [Int64]?, held: [Int64]? = nil) throws -> Agent {
        func list(_ key: String, _ ids: [Int64]?) -> String { ids.map { ",\"\(key)\":[\($0.map(String.init).joined(separator: ","))]" } ?? "" }
        let json = #"{"id":"dev","name":"Dev","status":"running""# + list("queued_messages", queued) + list("held_messages", held) + "}"
        return try JSONCoding.decoder.decode(Agent.self, from: Data(json.utf8))
    }

    func testDecodesTheQueueFromTheServer() throws {
        XCTAssertEqual(try agent(queued: [7, 9]).queuedMessages, [7, 9])
        XCTAssertNil(try agent(queued: nil).queuedMessages, "an older server")
    }

    func testAQueuedMessageIsMarkedQueuedUntilTheRunTakesIt() throws {
        XCTAssertEqual(QueueMark(msg(), in: try agent(queued: [7])), .queued)
        XCTAssertNil(QueueMark(msg(), in: try agent(queued: [])), "the run took it")
        XCTAssertNil(QueueMark(msg(), in: try agent(queued: nil)), "an older server")
    }

    /// #1135: a queued message `held_messages` lists waits for Loft's restart into its update, in the web's words.
    func testAHeldMessageIsMarkedHeld() throws {
        XCTAssertEqual(try agent(queued: [7, 9], held: [9]).heldMessages, [9])
        XCTAssertNil(try agent(queued: [7]).heldMessages, "an older server")
        XCTAssertEqual(QueueMark(msg(9), in: try agent(queued: [7, 9], held: [9])), .held)
        XCTAssertEqual(QueueMark(msg(7), in: try agent(queued: [7, 9], held: [9])), .queued)
        XCTAssertEqual(QueueMark(msg(7), in: try agent(queued: [7])), .queued, "without the field nothing changes")
        XCTAssertNil(QueueMark(msg(9), in: try agent(queued: [], held: [9])), "the run took it")
        XCTAssertEqual(QueueMark.heldText, "Waits for Loft to restart into its update")
    }

    func testACancelledMessageFromTheWebIsMarkedCancelled() throws {
        let m = try JSONCoding.decoder.decode(ChatMessage.self, from: Data(#"{"id":7,"agent_id":"dev","run_id":null,"role":"user","kind":"text","content":"Skip the iPad layout","meta":{"client_id":"c","cancelled":true},"created_at":"2026-11-24T12:00:00+00:00"}"#.utf8))
        XCTAssertTrue(m.isCancelled)
        XCTAssertEqual(QueueMark(m, in: try agent(queued: [])), .cancelled)
        XCTAssertFalse(msg().isCancelled)
    }

    /// #743: a message Send now delivered into the run is marked sent now, from the web's `meta.sent_now` too.
    func testAMessageSentNowIsMarkedSentNow() throws {
        let m = try JSONCoding.decoder.decode(ChatMessage.self, from: Data(#"{"id":7,"agent_id":"dev","run_id":null,"role":"user","kind":"text","content":"Add a dark mode toggle","meta":{"sent_now":true},"created_at":"2026-11-24T12:00:00+00:00"}"#.utf8))
        XCTAssertTrue(m.isSentNow)
        XCTAssertEqual(QueueMark(m, in: try agent(queued: [])), .sentNow)
        XCTAssertEqual(QueueMark(m, in: try agent(queued: [7])), .queued, "the queue wins while it holds it")
        XCTAssertFalse(msg().isSentNow)
    }

    func testCopyToBoxPutsTheTextAfterAnyDraft() {
        XCTAssertEqual(QueueMark.copiedToBox("", msg()), "Add a dark mode toggle")
        XCTAssertEqual(QueueMark.copiedToBox("  \n", msg()), "Add a dark mode toggle")
        XCTAssertEqual(QueueMark.copiedToBox("Also:", msg()), "Also:\n\nAdd a dark mode toggle")
    }

    /// #668, was the Mac UI test testCancelAQueuedMessageThenCopyItToTheBox (#1122): Cancel on a queued message turns
    /// it into a cancelled one, which offers Copy to box, and Copy to box puts its text in the message box.
    @MainActor
    func testCancellingAQueuedMessageMarksItCancelledForCopyToBox() async throws {
        let store = LoftStore(api: FixtureAPI(queued: true), cache: SnapshotStore(url: FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)))
        store.activate()
        for _ in 0..<50 where !store.canWrite { try await Task.sleep(for: .milliseconds(100)) }
        XCTAssertTrue(store.canWrite)
        try await store.loadConversation("orch")
        func mark(_ id: Int64) -> QueueMark? {
            store.conversation("orch").first { $0.id == id }.flatMap { m in store.agent("orch").flatMap { QueueMark(m, in: $0) } }
        }
        XCTAssertEqual(mark(15), .queued)
        XCTAssertEqual(mark(14), .cancelled, "only the already cancelled one offers Copy to box")

        let cancelled = try await store.cancelQueued(agentId: "orch", messageId: 15)
        XCTAssertTrue(cancelled)
        XCTAssertEqual(mark(15), .cancelled, "Cancel goes; Copy to box shows")
        let m = try XCTUnwrap(store.conversation("orch").first { $0.id == 15 })
        XCTAssertEqual(QueueMark.copiedToBox("", m), "Also add a dark mode toggle to the settings screen.")
        let again = try await store.cancelQueued(agentId: "orch", messageId: 15)
        XCTAssertFalse(again, "no longer queued")
    }

    /// #1135: Cancel on a held message takes it out of the held ones too, not only the queue (Send now shares that path).
    @MainActor
    func testCancellingAHeldMessageClearsItFromTheHeldOnes() async throws {
        let store = LoftStore(api: FixtureAPI(queued: true, held: true), cache: SnapshotStore(url: FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)))
        store.activate()
        for _ in 0..<50 where !store.canWrite { try await Task.sleep(for: .milliseconds(100)) }
        XCTAssertTrue(store.canWrite)
        XCTAssertEqual(store.agent("orch")?.heldMessages, [15])

        let cancelled = try await store.cancelQueued(agentId: "orch", messageId: 15)
        XCTAssertTrue(cancelled)
        XCTAssertEqual(store.agent("orch")?.heldMessages, [])
    }
}
