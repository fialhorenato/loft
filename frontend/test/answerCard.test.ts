import { test } from "node:test";
import assert from "node:assert/strict";
import { answerCard, asksSomething, listedOptions, offersAChoice, picksOne, question, yesNo } from "../src/lib/answerCard.ts";

// The iPhone's cases (ios/LoftTests/ChatRepliesTests.swift), so both apps agree on which messages ask.
test("only a message whose last paragraph, outside code, ends on a question asks", () => {
  assert.ok(asksSomething("Tests are green. Should I merge it now or wait for QA?"));
  assert.ok(asksSomething("Here's what I found.\n\nWant me to open a PR?"));
  assert.ok(asksSomething("Faço o merge agora?"));
  assert.ok(!asksSomething("Why did it fail? A missing key. I added it and the build is green."), "it answered itself");
  assert.ok(!asksSomething("Should I merge?\n\nNever mind, I merged it."));
  assert.ok(!asksSomething("```swift\nlet x = y ?? z\n```"), "a ? in code isn't a question");
  assert.ok(!asksSomething(""));
});

test("a question mark under closing emphasis or quotes still counts; one inside a code block ending the message doesn't", () => {
  assert.ok(asksSomething("**Publish these 2 tickets?**"));
  assert.ok(asksSomething("Should I use “port 7420?”"));
  assert.ok(!asksSomething("Run this?\n\n```sh\nls ?\n```\n\nDone, it ran."));
  assert.ok(asksSomething("Here it is:\n\n```sh\nls\n```\n\nRun it?"));
});

test("an either/or question offers a choice, in English or Portuguese", () => {
  assert.ok(offersAChoice("Should I merge it now or wait for QA?"));
  assert.ok(offersAChoice("Faço o merge agora ou espero?"));
  assert.ok(!offersAChoice("Should I retry the failed run?"));
  assert.ok(!offersAChoice("Should I order the tickets?"), "'or' inside a word");
});

test("a question picks one when it starts with which or says prefer, not when it's an either/or", () => {
  for (const q of ["Which do you prefer?", "Qual porta?", "Both work. Which one?", "Do you prefer the first?", "Qual preferes?", "So, which one?"]) assert.ok(picksOne(q), q);
  for (const q of ["What do you think?", "How should I proceed?", "Which is fine. What now?", "Merge now or wait for QA?", "Should I merge it, preferably today?"]) assert.ok(!picksOne(q), q);
});

test("Yes/No only for a question answered by yes or no", () => {
  for (const q of ["Publish these 2 tickets?", "Should I retry the failed run?", "Faço o merge agora?", "Tests are green. Want me to open a PR?"]) assert.ok(yesNo(q), q);
  for (const q of ["Which port should it use?", "What do you want to call it?", "Qual porta?", "O que faço agora?", "Merge now or wait for QA?", "So, which one?", "OK, what now?"]) assert.ok(!yesNo(q), q);
});

test("the card quotes the last paragraph, without a list it starts with", () => {
  assert.equal(question("Here's the plan:\n\n- #1 API\n- #2 Web\n\nPublish these 2 tickets?"), "Publish these 2 tickets?");
  assert.equal(question("1. Merge now\n2. Wait for QA\nWhich do you prefer, merging or waiting?"), "Which do you prefer, merging or waiting?");
  assert.equal(question("Two ways.\nShould I merge?"), "Two ways. Should I merge?");
});

test("the numbered or bulleted list right before the question gives the options", () => {
  assert.deepEqual(listedOptions("Two ways:\n\n1. **Merge now**\n2. Wait for `QA`\n\nMerge now or wait for QA?"), ["Merge now", "Wait for QA"]);
  assert.deepEqual(listedOptions("- Rebase,\n  which rewrites history\n- Merge\n- Squash.\nWhich one, rebase or merge or squash?"), ["Rebase", "Merge", "Squash"]);
  assert.deepEqual(listedOptions("1) Ship it or\n\n2) Hold it\n\nShip or hold?"), ["Ship it", "Hold it"], "loose list, trailing 'or' dropped");
  assert.deepEqual(listedOptions("- A\n- B\n\nThat's all.\n\nShip or hold?"), [], "a paragraph between the list and the question");
  assert.deepEqual(listedOptions("Ship or hold?"), []);
  assert.deepEqual(listedOptions("- Rebase on main\n\t- squashed into one commit\n- Merge main in\n\nWhich one?"), ["Rebase on main", "Merge main in"], "a tab nests an item");
});

const m = (id: number, role: string, content: string, kind = "text") => ({ id, role, kind, content });

test("the Lead's ticket list ending 'Publish these 2 tickets?' gets Yes and No, not a button per ticket", () => {
  const c = answerCard([m(1, "user", "plan it"), m(2, "assistant", "Tickets:\n\n- #1 API\n- #2 Web\n\nPublish these 2 tickets?")], false);
  assert.deepEqual(c && { id: c.message.id, question: c.question, answers: c.answers }, { id: 2, question: "Publish these 2 tickets?", answers: ["Yes", "No"] });
});

test("an either/or question gets only Reply…, with or without a list before it", () => {
  assert.deepEqual(answerCard([m(1, "assistant", "Merge now or wait for QA?")], false)?.answers, []);
  assert.deepEqual(answerCard([m(1, "assistant", "1. Merge now\n2. Wait for QA\n\nMerge now or wait for QA?")], false)?.answers, []);
  assert.deepEqual(answerCard([m(1, "assistant", "Status:\n- Tests pass\n- CI green\n\nMerge now or wait for QA?")], false)?.answers, []);
  assert.deepEqual(answerCard([m(1, "assistant", "I changed:\n- store.rs\n- db.rs\n\nShould I open a PR or keep going?")], false)?.answers, []);
  const qa = "Status:\n- Tests pass on the settings branch after the rebase\n- CI green on every job including the slow iOS one\n- Docs updated\n\nShould I merge now or wait for QA?";
  assert.deepEqual(answerCard([m(1, "assistant", qa)], false)?.answers, [], "Mobile QA's case on #1018");
  assert.ok(!yesNo("Should I merge now or wait for QA?"), "and no Yes/No");
  assert.deepEqual(answerCard([m(1, "assistant", "- Rebase\n- Merge\n\nSo, which one?")], false)?.answers, ["Rebase", "Merge"]);
  const many = Array.from({ length: 7 }, (_, i) => `- Option ${i}`).join("\n");
  assert.deepEqual(answerCard([m(1, "assistant", `${many}\n\nOption 0 or another?`)], false)?.answers, [], "too many for buttons");
  assert.deepEqual(answerCard([m(1, "assistant", "Which port should it use?")], false)?.answers, [], "an open question: Reply… only");
});

// Dineout Lead's chat, 2026-12-08 (#1014): an open "which" question after a list picks from it.
const twoWays = "You can either:\n- allow serving the admin app against a mocked API …; or\n- take the two screenshots yourself: …\n\nWhich do you prefer?";

test("an open question after a list of 2–6 options offers them; without a list, or with more, Reply… only", () => {
  assert.deepEqual(answerCard([m(1, "assistant", twoWays)], false)?.answers, ["allow serving the admin app against a mocked API …", "take the two screenshots yourself: …"]);
  assert.deepEqual(answerCard([m(1, "assistant", "Which do you prefer?")], false)?.answers, []);
  const many = Array.from({ length: 7 }, (_, i) => `- Option ${i}`).join("\n");
  assert.deepEqual(answerCard([m(1, "assistant", `${many}\n\nWhich do you prefer?`)], false)?.answers, []);
});

test("an open question that doesn't pick from the list above it gets Reply… only, not the list's items", () => {
  assert.deepEqual(answerCard([m(1, "assistant", "Status:\n- Tests pass\n- CI green\n- Docs updated\n\nWhat do you think?")], false)?.answers, []);
  assert.deepEqual(answerCard([m(1, "assistant", "I changed:\n- store.rs\n- db.rs\n\nHow should I proceed?")], false)?.answers, []);
  assert.deepEqual(answerCard([m(1, "assistant", "- Rebase\n- Merge\n\nWhich one?")], false)?.answers, ["Rebase", "Merge"]);
  assert.deepEqual(answerCard([m(1, "assistant", "- Rebase\n- Merge\n\nQual preferes?")], false)?.answers, ["Rebase", "Merge"]);
});

test("no card when the question is in code or followed by more text, after the user's message, or while something else waits on the user", () => {
  assert.equal(answerCard([m(1, "assistant", "```\nok?\n```")], false), null);
  assert.equal(answerCard([m(1, "assistant", "Should I merge?\n\nNever mind, I merged it.")], false), null);
  assert.equal(answerCard([m(1, "assistant", "Should I merge?"), m(2, "user", "Yes")], false), null, "answered");
  assert.equal(answerCard([m(1, "assistant", "Should I merge?"), m(2, "user", "From QA: tests pass")], false), null, "another agent's message came in");
  assert.equal(answerCard([m(1, "assistant", "Should I merge?")], true), null, "a permission, AskUserQuestion or grill");
  assert.equal(answerCard([], false), null);
});

test("tool rows and notices after the question don't hide the card; the agent's next text that doesn't ask does", () => {
  const asked = [m(1, "assistant", "Should I merge?"), m(2, "system", "", "run_end"), m(3, "assistant", "{}", "tool_use")];
  assert.equal(answerCard(asked, false)?.message.id, 1);
  assert.equal(answerCard([...asked, m(4, "assistant", "Merged it anyway.")], false), null);
});
