import XCTest
@testable import LoftKit

/// New project's "Who plans it" (#878), as the web's `planners`.
final class NewProjectTests: XCTestCase {
    private func agent(_ id: String, role: String?, group: String? = nil) -> Agent {
        Agent(id: id, name: id.uppercased(), status: "idle", role: role, group: group)
    }

    func testLoftIsFirstThenTheLeadsInTeamOrder() {
        let agents = [agent("d", role: "dev"), agent("a", role: "lead", group: " Acme "), agent("b", role: "lead", group: "  ")]
        XCTAssertEqual(NewProject.planners(agents), [
            .init(id: "loft", label: "Loft (sets up a new team)"),
            .init(id: "a", label: "A · Acme"),
            .init(id: "b", label: "B"),
        ])
        XCTAssertEqual(NewProject.planners(agents).first?.id, NewProject.guideId, "the default")
        XCTAssertEqual(NewProject.guideId, "loft", "the backend's setup::LOFT_ID")
    }

    func testWithNoLeadLoftIsTheOnlyChoice() {
        XCTAssertEqual(NewProject.planners([agent("d", role: "dev"), agent("c", role: nil)]).map(\.id), ["loft"])
        XCTAssertEqual(NewProject.planners([]).map(\.id), ["loft"])
    }

    func testCreateDecodesTheAgentToOpen() throws {
        let json = #"{"ok":true,"project":{"name":"on-call","path":"~/projects/on-call"},"agent_id":"loft","session_id":null}"#
        let c = try JSONCoding.decoder.decode(NewProject.Created.self, from: Data(json.utf8))
        XCTAssertEqual(c, .init(project: .init(name: "on-call", path: "~/projects/on-call"), agentId: "loft"))
    }

    @MainActor
    func testCreatingWithLoftOpensLoftsChatWithTheSetUpMessage() async throws {
        let api = FixtureAPI()
        let c = try await api.createProject(name: "on-call", idea: "A pager rota.", plannerId: NewProject.guideId)
        XCTAssertEqual(c.agentId, "loft")
        let agents = try await api.agents()
        XCTAssertTrue(agents.contains { $0.id == "loft" })
        let sent = try await api.messages(agentId: "loft", limit: 50, before: nil).filter { $0.role == "user" }.map(\.content)
        XCTAssertEqual(sent.count, 1)
        XCTAssertTrue(sent[0].contains("new project on-call") && sent[0].contains("A pager rota."), sent[0])
    }
}
