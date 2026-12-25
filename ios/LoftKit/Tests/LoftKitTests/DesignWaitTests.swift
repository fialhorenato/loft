import XCTest
@testable import LoftKit

/// #1126: a Delivery whose UI tickets wait for the design (`design_wait`, #1124) says so on the iPhone and Mac cards,
/// worded like the web's DesignWait.tsx, instead of a bare "Running.".
final class DesignWaitTests: XCTestCase {
    private func delivery(_ json: String) throws -> IssueDelivery {
        try JSONCoding.decoder.decode(IssueDelivery.self, from: Data(json.utf8))
    }

    func testARunningDeliveryNamesTheTicketsWaitingForTheDesign() throws {
        let d = try delivery(#"""
        {"state":"running","started":true,"agent_id":null,"agent_name":null,"pr":null,"state_line":{"tone":"running","text":"Running."},
         "design_wait":{"tickets":["#41"],"designer":{"agent_id":"d1","agent_name":"Iris"}}}
        """#)
        XCTAssertEqual(d.designWait?.designer?.agentName, "Iris")
        XCTAssertEqual(d.designWaitLine, "#41 waits for your design approval. It starts once you approve the mockup in the UI grill.")
        XCTAssertEqual(d.progressLine(issue: 41), "Started. #41 closes when the PR merges.", "no agent is on it yet, but none is gone")
    }

    func testBeforeStartItCountsThemAndAfterItNamesThem() {
        let two = IssueDelivery.DesignWait(tickets: ["#41", "#42"])
        XCTAssertEqual(two.text(started: false), "2 UI tickets wait for your design approval. They start once you approve the mockups in the UI grill.")
        XCTAssertEqual(IssueDelivery.DesignWait(tickets: ["#41", "#42", "#43"]).text(started: true),
                       "#41, #42 and #43 wait for your design approval. They start once you approve the mockups in the UI grill.")
        XCTAssertEqual(IssueDelivery.DesignWait(tickets: ["“Fix. Then ship”"]).text(started: true),
                       "“Fix. Then ship” waits for your design approval. It starts once you approve the mockup in the UI grill.")
    }

    func testNothingWaitsWithoutIt() throws {
        let d = try delivery(#"{"state":"running","started":true,"agent_id":null,"agent_name":null,"pr":7}"#)
        XCTAssertNil(d.designWaitLine, "no design_wait, or an older backend")
        XCTAssertEqual(d.progressLine(issue: 41), "Started on PR #7; the agent building it is gone. #41 closes when the PR merges.")
    }

    /// Designer (2) on #1128: before the start, a standalone ticket's own card says "This ticket", like the web.
    func testAStandaloneTicketsCardSaysThisTicketBeforeItStarts() throws {
        let planned = try delivery(##"{"state":"planned","started":false,"agent_id":null,"agent_name":null,"pr":null,"design_wait":{"tickets":["#41"],"designer":null}}"##)
        XCTAssertEqual(planned.designWaitLine, "This ticket waits for your design approval. It starts once you approve the mockup in the UI grill.")
        let spec = try delivery(##"{"state":"planned","started":false,"agent_id":null,"agent_name":null,"pr":null,"spec":true,"design_wait":{"tickets":["#41"],"designer":null}}"##)
        XCTAssertEqual(spec.designWaitLine, "1 UI ticket waits for your design approval. It starts once you approve the mockup in the UI grill.")
    }

    /// The end card's started line names who waits for the design, like the web's EndCard (#1125).
    func testTheEndCardsStartedLineSaysWhoWaitsForTheDesign() throws {
        let s = try JSONCoding.decoder.decode(EndCard.Delivery.Started.self, from: Data(#"""
        {"ticket":0,"title":"","agent_id":"lead","agent_name":"Lead","at":"2026-12-09T10:00:00Z","design":["#41","#42"]}
        """#.utf8))
        XCTAssertEqual(s.label(local: false), "Delivery started · #41 and #42 wait for your design approval")
        var lead = s
        lead.design = nil
        XCTAssertEqual(lead.label(local: false), "Delivery started · Lead hands out the tickets")
    }
}
