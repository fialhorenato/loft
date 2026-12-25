import XCTest
@testable import Loft
@testable import LoftKit

final class ChatRepliesTests: XCTestCase {
    func testOnlyAMessageThatEndsOnAQuestionGetsReplies() {
        XCTAssertTrue(ChatReplies.asksSomething("Tests are green. Should I merge it now or wait for QA?"))
        XCTAssertTrue(ChatReplies.asksSomething("Here's what I found.\n\nWant me to open a PR?"))
        XCTAssertTrue(ChatReplies.asksSomething("Faço o merge agora?"))
        XCTAssertFalse(ChatReplies.asksSomething("Why did it fail? A missing key. I added it and the build is green."), "it answered itself")
        XCTAssertFalse(ChatReplies.asksSomething("Should I merge?\n\nNever mind, I merged it."))
        XCTAssertFalse(ChatReplies.asksSomething("```swift\nlet x = y ?? z\n```"), "a ? in code isn't a question")
        XCTAssertFalse(ChatReplies.asksSomething(""))
    }

    func testAnAskUserQuestionGetsNoSuggestions() {
        func m(_ meta: JSONValue? = nil, role: String = "assistant", kind: String = "text") -> ChatMessage {
            ChatMessage(id: 1, agentId: "a", runId: nil, role: role, kind: kind, content: "Ship it behind a flag?", meta: meta, createdAt: .now)
        }
        XCTAssertTrue(ChatReplies.wanted(for: m()))
        let question: JSONValue = ["question": ["options": .array([["label": "Behind a flag"], ["label": "Ship to everyone"]]), "answered": false]]
        XCTAssertFalse(ChatReplies.wanted(for: m(question)), "its answers are the buttons")
        XCTAssertFalse(ChatReplies.wanted(for: m(role: "user")))
        XCTAssertFalse(ChatReplies.wanted(for: m(kind: "thinking")))
    }

    func testABareYesOrNoIsDroppedForAnEitherOrQuestion() {
        let q = "Should I merge it now or wait for QA?"
        XCTAssertEqual(ChatReplies.shown(["Yes", "No", "Later"], for: q), [], "only Later is left: one isn't a choice")
        XCTAssertEqual(ChatReplies.shown(["Merge now", "Wait for QA"], for: q), ["Merge now", "Wait for QA"])
        XCTAssertEqual(ChatReplies.shown(["Yes", "No"], for: "Should I retry the failed run?"), ["Yes", "No"])
        XCTAssertEqual(ChatReplies.shown(["Sim", "Não", "Depois"], for: "Faço o merge agora ou espero?"), [])
    }

    /// Dineout Lead's chat, 2026-12-08 (#1014): an open "which" question after a list picks from it.
    func testAnOpenQuestionAfterAListOffersItsOptions() {
        let twoWays = "You can either:\n- allow serving the admin app against a mocked API …; or\n- take the two screenshots yourself: …\n\nWhich do you prefer?"
        XCTAssertEqual(ChatReplies.listedReplies(twoWays), ["allow serving the admin app against a mocked API …", "take the two screenshots yourself: …"])
        XCTAssertEqual(ChatReplies.listedReplies("1. **Merge now**\n2. Wait for `QA`\n\nMerge now or wait for QA?"), [], "an either/or gets Reply… only")
        XCTAssertEqual(ChatReplies.listedReplies("Status:\n- Tests pass\n- CI green\n\nMerge now or wait for QA?"), [])
        XCTAssertEqual(ChatReplies.listedReplies("I changed:\n- store.rs\n- db.rs\n\nShould I open a PR or keep going?"), [])
        let qa = "Status:\n- Tests pass on the settings branch after the rebase\n- CI green on every job including the slow iOS one\n- Docs updated\n\nShould I merge now or wait for QA?"
        XCTAssertEqual(ChatReplies.listedReplies(qa), [], "Mobile QA's case on #1018")
        XCTAssertFalse(ChatReplies.asksYesOrNo(ChatReplies.question(qa)), "and no Yes/No")
        XCTAssertEqual(ChatReplies.shown(["Yes", "No"], for: ChatReplies.question(qa)), [])
        XCTAssertEqual(ChatReplies.listedReplies("- Rebase\n- Merge\n\nSo, which one?"), ["Rebase", "Merge"], "a leading So, is skipped")
        XCTAssertFalse(ChatReplies.asksYesOrNo("So, which one?"))
        XCTAssertFalse(ChatReplies.asksYesOrNo("OK, what now?"))
        XCTAssertTrue(ChatReplies.asksYesOrNo("And should I merge it?"))
        XCTAssertFalse(ChatReplies.picksOne("Should I merge it, preferably today?"), "prefer is a word, not a prefix")
        XCTAssertTrue(ChatReplies.picksOne("Qual preferes?"))
        XCTAssertEqual(ChatReplies.listedReplies("Tickets:\n\n- #1 API\n- #2 Web\n\nPublish these 2 tickets?"), [], "yes/no is about the whole list")
        XCTAssertEqual(ChatReplies.listedReplies("Which do you prefer?"), [], "no list")
        let many = (0..<7).map { "- Option \($0)" }.joined(separator: "\n")
        XCTAssertEqual(ChatReplies.listedReplies(many + "\n\nWhich do you prefer?"), [], "too many for buttons")
        XCTAssertEqual(ChatReplies.listedReplies("- A\n- B\n\nThat's all.\n\nWhich one?"), [], "a paragraph between the list and the question")
    }

    /// A list that isn't the options (a status, the files changed) isn't offered for an open question.
    func testAnOpenQuestionThatDoesNotPickGetsNoListedReplies() {
        XCTAssertEqual(ChatReplies.listedReplies("Status:\n- Tests pass\n- CI green\n- Docs updated\n\nWhat do you think?"), [])
        XCTAssertEqual(ChatReplies.listedReplies("I changed:\n- store.rs\n- db.rs\n\nHow should I proceed?"), [])
        XCTAssertEqual(ChatReplies.listedReplies("- Rebase\n- Merge\n\nQual preferes?"), ["Rebase", "Merge"])
        XCTAssertEqual(ChatReplies.listedReplies("- Rebase\n \t- squashed\n- Merge\n\nWhich one?"), ["Rebase", "Merge"], "two whitespace characters of any kind nest an item, as on the web")
        XCTAssertEqual(ChatReplies.listedReplies("- Rebase on main\n\t- squashed into one commit\n- Merge main in\n\nWhich one?"), ["Rebase on main", "Merge main in"], "a tab nests an item")
        XCTAssertTrue(ChatReplies.picksOne("Do you prefer the first?"))
        XCTAssertFalse(ChatReplies.picksOne("Which is fine. What now?"))
    }

    /// A long option stacks the replies one per row instead of cutting it off in a sideways chip (#1017).
    func testALongReplyStacksTheSuggestions() {
        XCTAssertFalse(SuggestedReplies.stacks(["Merge now", "Wait for QA"]))
        XCTAssertTrue(SuggestedReplies.stacks(["Merge now", "take the two screenshots yourself: the gift card list"]))
    }
}
