import { test } from "node:test";
import assert from "node:assert/strict";
import { progress, stepText, swapped, type LiveDelivery } from "../src/lib/liveWork.ts";

const ticket = (number: number, state: string) => ({ number, title: `T${number}`, state, skipped: "" });

const delivery = (over: Partial<LiveDelivery> = {}): LiveDelivery => ({
  state: "running", started: true, agent_id: null, agent_name: null, pr: 7, state_line: { tone: "running", text: "Running." },
  can_pause: true, can_resume: false, repo: "o/r", spec: 1, standalone: false, title: "Search filters", issue_id: "i1",
  project: "loft", created_at: "2026-12-01T10:00:00Z", tickets: [ticket(2, "closed"), ticket(3, "started"), ticket(4, "open")],
  steps: [{ agent_id: "a", agent_name: "Dev", ticket: 3, title: "T3", what: null, since: "2026-12-03T09:00:00Z" }], ...over,
});

test("progress counts closed tickets of all", () => {
  assert.deepEqual(progress(delivery()), { done: 1, total: 3 });
  assert.deepEqual(progress({ tickets: undefined }), { done: 0, total: 0 });
});

test("a step names its ticket, or what it does without one", () => {
  assert.equal(stepText({ ticket: 604, title: "Filter chips", what: null }), "#604 Filter chips");
  assert.equal(stepText({ ticket: 604, title: null, what: null }), "#604");
  assert.equal(stepText({ ticket: null, title: null, what: "the final review" }), "the final review");
  assert.equal(stepText({ ticket: 992, title: "Priority", what: null, step: "QA + Security" }), "#992 Priority · QA + Security");
  assert.equal(stepText({ ticket: 993, title: null, what: null, step: "Build" }), "#993 · Build");
});

test("Pause swaps the row to Paused with nobody on it; Resume back to running", () => {
  const paused = swapped(delivery(), "pause");
  assert.equal(paused.state_line?.tone, "paused");
  assert.deepEqual([paused.can_pause, paused.can_resume, paused.steps.length], [false, true, 0]);
  const resumed = swapped(delivery({ state: "stalled", state_line: { tone: "stalled", text: "Stalled: x." }, can_pause: false, can_resume: true }), "resume");
  assert.deepEqual([resumed.state, resumed.state_line?.tone, resumed.can_pause, resumed.can_resume], ["running", "running", true, false]);
  assert.equal(resumed.steps.length, 1, "its steps stay until the next read");
});
