import { test } from "node:test";
import assert from "node:assert/strict";
import { askQuestion, chosenAnswers } from "../src/lib/askUser.ts";
import { answerCard } from "../src/lib/answerCard.ts";

const opts = [{ label: "Publish", recommended: true }, { label: "Change something", recommended: false }];
const ask = (id: number, answered = false) => ({ id, role: "assistant", kind: "text", content: "Publish these 3 tickets?", meta: { question: { options: opts, answered } } });
const user = (id: number, content: string, meta: Record<string, any> = {}) => ({ id, role: "user", kind: "text", content, meta });

test("a message's ask_user question: its options, the recommended one, and whether it's answered", () => {
  assert.deepEqual(askQuestion(ask(1)), { options: opts, answered: false });
  assert.equal(askQuestion(ask(1, true))?.answered, true);
  assert.equal(askQuestion({ meta: {} }), null);
  assert.equal(askQuestion({ meta: { question: "no options" } }), null);
});

test("the option chosen is the label the user's next message says, tapped or typed the same", () => {
  const chosen = chosenAnswers([ask(1, true), user(2, "Publish"), ask(3, true), user(4, " change SOMETHING ")]);
  assert.deepEqual([...chosen], [[1, "Publish"], [3, "Change something"]]);
});

test("a question answered with something else, or still open, has no chosen option", () => {
  assert.equal(chosenAnswers([ask(1, true), user(2, "Wait, drop the second ticket")]).size, 0);
  assert.equal(chosenAnswers([ask(1)]).size, 0);
  // Only the next message answers: a later "Publish" is about something else.
  assert.equal(chosenAnswers([ask(1, true), user(2, "Hmm"), user(3, "Publish")]).size, 0);
  // Another agent's message isn't the user's answer.
  assert.equal(chosenAnswers([ask(1), user(2, "Publish", { from_agent: { id: "x" } })]).size, 0);
});

test("a reply taken back, or one for other agents, isn't the answer: the next one is", () => {
  const chosen = chosenAnswers([ask(1), user(2, "Publish", { cancelled: true }), user(3, "@Dev look", { mentions_only: true }), user(4, "Change something")]);
  assert.deepEqual([...chosen], [[1, "Change something"]]);
});

test("an ask_user question gets no answer card above the composer: its buttons are under it", () => {
  assert.equal(answerCard([ask(1)], false), null);
  assert.ok(answerCard([{ ...ask(1), meta: {} }], false), "the same text without ask_user still gets a card");
});
