// Run with `npm test` (Node's own test runner; Node strips the types).
import { test } from "node:test";
import assert from "node:assert/strict";
import { hopTo, interviewOpen, interviewPath, interviewShows, nextQuestion, questionAnchor, roundWait, STOPPED_GRACE_MS, stopPageOverscroll } from "../src/lib/interview.ts";
import type { GrillQuestion, GrillSession } from "../src/lib/api.ts";

const session = (over: Partial<GrillSession>): GrillSession => ({
  session_id: "s", agent_id: "a", state: "active", end_reason: null, topic: "t", round: 2, total: 3, answered: 1,
  waiting: false, questions: [{ id: "q", state: "open" } as GrillQuestion], started_at: "", updated_at: "2026-12-03T18:00:00Z", ...over,
});

test("the full-screen interview is a modal over the agent's chat, kept in its URL", () => {
  assert.equal(interviewPath("a1"), "/agents/a1?interview=1");
  assert.equal(interviewOpen(new URL(interviewPath("a1"), "http://x").search), true);
  assert.equal(interviewOpen("?interview=0"), false);
  assert.equal(interviewOpen(""), false);
});

test("it shows the open round, paused or not, and waits while the agent prepares one", () => {
  assert.equal(interviewShows(session({})), "round");
  assert.equal(interviewShows(session({ state: "paused" })), "round", "a paused round can still be answered");
  assert.equal(interviewShows(session({ waiting: true })), "waiting", "sent: the next round is coming");
  assert.equal(interviewShows(session({ state: "preparing", round: null })), "waiting", "the first round is coming");
  assert.equal(interviewShows(session({ questions: null })), "waiting", "a round whose questions haven't loaded isn't a blank page");
});

test("with no interview, or an ended one, it shows none", () => {
  assert.equal(interviewShows(null), "none");
  assert.equal(interviewShows(session({ state: "ended" })), "none");
});

const q = (id: string, state: GrillQuestion["state"]) => ({ id, state }) as GrillQuestion;

test("the bar points at the round's first unanswered question", () => {
  const qs = [q("a", "answered"), q("b", "discuss"), q("c", "open"), q("d", "open")];
  assert.deepEqual(nextQuestion(session({ questions: qs })), { n: 3, total: 4, id: "c" });
  assert.deepEqual(nextQuestion(session({ questions: [q("a", "decided"), q("b", "open")], state: "paused" })), { n: 2, total: 2, id: "b" });
});

test("with every question answered, or no open round, there's nowhere to jump", () => {
  assert.equal(nextQuestion(session({ questions: [q("a", "answered"), q("b", "decided")] })), null);
  assert.equal(nextQuestion(session({ questions: [q("a", "open")], waiting: true })), null);
  assert.equal(nextQuestion(null), null);
});

test("a question card's anchor names its session, round and question", () => {
  assert.equal(questionAnchor("s1", 2, "q3"), "s1:2:q3");
});

const sent = Date.parse("2026-12-03T18:00:00Z");
const later = sent + STOPPED_GRACE_MS + 1;

test("while a round is prepared, the wait is live as long as the agent runs", () => {
  assert.deepEqual(roundWait(session({ state: "preparing", round: null }), true, later), { kind: "live", text: "Preparing the first round…" });
  assert.deepEqual(roundWait(session({ waiting: true }), true, later), { kind: "live", text: "Preparing round 3…" });
});

test("right after Send round, before the agent's run reports in, the wait is live, not stopped", () => {
  const s = session({ waiting: true, updated_at: new Date(sent).toISOString() });
  assert.deepEqual(roundWait(s, false, sent + 2_000), { kind: "live", text: "Preparing round 3…" });
  assert.deepEqual(roundWait(s, false, sent + STOPPED_GRACE_MS), { kind: "live", text: "Preparing round 3…" });
  assert.deepEqual(roundWait(s, false, later), { kind: "stopped", text: "Stopped before round 3" });
});

test("a wait whose run ended without the round says so instead of spinning", () => {
  assert.deepEqual(roundWait(session({ waiting: true }), false, later), { kind: "stopped", text: "Stopped before round 3" });
  assert.deepEqual(roundWait(session({ state: "preparing", round: null }), false, later), { kind: "stopped", text: "Stopped before the first round" });
});

test("a paused wait reads Paused, running or not", () => {
  assert.deepEqual(roundWait(session({ state: "paused", waiting: true }), true, later), { kind: "paused", text: "Paused · Preparing round 3" });
  assert.deepEqual(roundWait(session({ state: "paused", waiting: true }), false, later), { kind: "paused", text: "Paused · Preparing round 3" });
});

test("an open round, or an ended interview, isn't a wait", () => {
  assert.equal(roundWait(session({}), true, later), null);
  assert.equal(roundWait(session({ state: "paused" }), false, later), null);
  assert.equal(roundWait(session({ state: "ended", waiting: true }), true, later), null);
});

test("while the modal is open the page doesn't overscroll, and closing it puts the page's setting back", () => {
  const doc = { documentElement: { style: { overscrollBehaviorY: "" } }, body: { style: { overscrollBehaviorY: "auto" } } };
  const restore = stopPageOverscroll(doc);
  assert.equal(doc.documentElement.style.overscrollBehaviorY, "none");
  assert.equal(doc.body.style.overscrollBehaviorY, "none");
  restore();
  assert.equal(doc.documentElement.style.overscrollBehaviorY, "");
  assert.equal(doc.body.style.overscrollBehaviorY, "auto");
});

test("Safari's arrows hop from the field just left to the next or previous answer, then stay at either end", () => {
  const fields = ["q1", "q2", "q3", "note"];
  assert.equal(hopTo(fields, "q2", 1), "q3");
  assert.equal(hopTo(fields, "q3", 1), "note", "the Round note comes after the answers");
  assert.equal(hopTo(fields, "q2", -1), "q1");
  assert.equal(hopTo(fields, "note", 1), "note", "past the end, focus stays");
  assert.equal(hopTo(fields, "q1", -1), "q1", "before the start, focus stays");
  assert.equal(hopTo(fields, "close", 1), "q1", "from outside the fields, the first one");
  assert.equal(hopTo(fields, null, -1), "note", "from nowhere, going back, the last one");
  assert.equal(hopTo([], null, 1), null);
});
