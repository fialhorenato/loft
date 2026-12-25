import { test } from "node:test";
import assert from "node:assert/strict";
import { cardOf, deliveryWork, hrefOf, LINE_TONE, linePath, liveHref, liveTeam, pendingAsks, sinceOf, stateOf, type LiveAgent } from "../src/lib/liveView.ts";
import type { LiveDelivery } from "../src/lib/liveWork.ts";

const agent = (id: string, over: Partial<LiveAgent> = {}): LiveAgent => ({
  id, name: id, project: "loft", group: "loft", role: "dev", avatar: { svg: "<svg/>" }, status: "idle", status_text: "", last_run_at: "2026-12-07T10:00:00Z", ...over,
});

test("each state: Needs you, Working, Waiting and Idle", () => {
  assert.equal(stateOf(agent("a", { status: "waiting", running: true })), "needs_you", "a permission or answers it waits for");
  assert.equal(stateOf(agent("a", { status: "running", running: true })), "working");
  assert.equal(stateOf(agent("a", { status: "running", running: true, waiting_on: ["CI"] })), "waiting");
  assert.equal(stateOf(agent("a", { status: "idle" })), "idle");
  assert.equal(stateOf(agent("a", { status: "running", running: false })), "idle", "a saved status alone isn't Working");
});

test("since: the oldest pending ask, the wait, the run's start, and none when Idle", () => {
  const asks = pendingAsks([
    { id: "p2", agent_id: "a", status: "pending", created_at: "2026-12-07T11:40:00Z" },
    { id: "p1", agent_id: "a", status: "pending", created_at: "2026-12-07T11:20:00Z" },
    { id: "p0", agent_id: "a", status: "denied", created_at: "2026-12-07T09:00:00Z" },
  ]);
  assert.equal(sinceOf(agent("a", { status: "waiting" }), undefined, asks), "2026-12-07T11:20:00Z", "the oldest ask still pending");
  assert.equal(sinceOf(agent("b", { status: "waiting" }), undefined, asks), null, "no pending ask known yet: no since");
  assert.equal(sinceOf(agent("a", { running: true, waiting_on: ["x"], waiting_since: "2026-12-07T11:00:00Z" })), "2026-12-07T11:00:00Z");
  assert.equal(sinceOf(agent("a", { running: true })), "2026-12-07T10:00:00Z");
  assert.equal(sinceOf(agent("a")), null, "Idle: when the last run ended isn't known, so no since");
  assert.equal(sinceOf(agent("a", { status: "error" })), null, "Error: nor when the run failed");
  assert.equal(cardOf(agent("a", { status: "waiting" }), asks).since, "2026-12-07T11:20:00Z");
});

test("a card: its state's word, its status line, dimmed when Idle, and it opens the chat", () => {
  const c = cardOf(agent("a1", { name: "Moss", running: true, status_text: " Building #982 " }));
  assert.deepEqual([c.label, c.line, c.dim, c.href], ["Working", "Building #982", false, "/agents/a1"]);
  const idle = cardOf(agent("a2"));
  assert.deepEqual([idle.label, idle.dim], ["Idle", true]);
  assert.equal(cardOf(agent("a3", { status: "waiting" })).label, "Needs you");
});

test("cards go Needs you, Working, Waiting, Idle, then by name; the Lead is the hub, not a card", () => {
  const v = liveTeam([
    agent("zed"),
    agent("lead", { role: "lead", running: true }),
    agent("bea", { running: true, waiting_on: ["CI"] }),
    agent("cal", { running: true }),
    agent("amy", { running: true }),
    agent("dot", { status: "waiting" }),
    agent("other", { group: "acme", status: "waiting" }),
  ], "loft");
  assert.deepEqual(v.cards.map((c) => c.agent.id), ["dot", "amy", "cal", "bea", "zed"]);
  assert.ok("lead" in v.hub && v.hub.lead.agent.id === "lead" && v.hub.lead.label === "Working");
});

test("a team with no Lead has its name as the hub", () => {
  const v = liveTeam([agent("a", { group: "acme" })], "acme");
  assert.deepEqual(v.hub, { name: "acme" });
  assert.equal(v.cards.length, 1);
});

test("the Live view link carries the team, and an agent with no group gets the plain link", () => {
  assert.equal(liveHref("my team"), "/live?team=my%20team");
  assert.equal(liveHref(""), "/live", "an agent with no group");
  assert.equal(liveHref(), "/live");
});

const delivery = (over: Partial<LiveDelivery>): Pick<LiveDelivery, "steps" | "waiting"> => ({ steps: [], waiting: [], ...over });
const step = (agent_id: string, over: object = {}) => ({ agent_id, agent_name: agent_id, ticket: 977, title: "Quiet fold", what: null, step: "QA + Security", since: "2026-12-07T11:30:00Z", ...over });
const wait = (agent_id: string, on: "review" | "ci", over: object = {}) => ({ agent_id, agent_name: agent_id, ticket: 979, title: "Export agent", on, since: "2026-12-07T11:10:00Z", ...over });

test("in a Delivery: the card shows the ticket, its title and step, since that step's run", () => {
  const work = deliveryWork({
    deliveries: [
      delivery({ steps: [step("qa"), step("lead", { ticket: null, title: null, what: "handing out tickets", step: null })] }),
      delivery({ steps: [step("qa", { ticket: 1 })] }),
    ] as LiveDelivery[],
  });
  const c = cardOf(agent("qa", { running: true, status_text: "Reading the diff", last_run_at: "2026-12-07T09:00:00Z" }), new Map(), work.get("qa"));
  // The step apart from the ticket, so a long title is cut and the step still shows.
  assert.deepEqual([c.state, c.line, c.step, c.since], ["working", "#977 Quiet fold", "QA + Security", "2026-12-07T11:30:00Z"], "its first step, not its status line");
  // A step with no ticket says what it does, as a line of its own: it starts with a capital.
  const lead = cardOf(agent("lead", { running: true }), new Map(), work.get("lead"));
  assert.deepEqual([lead.line, lead.step], ["Handing out tickets", null]);
  const final = deliveryWork({ deliveries: [delivery({ steps: [step("rev", { ticket: null, title: null, what: "the final review", step: null })] })] as LiveDelivery[] });
  assert.equal(final.get("rev")!.line, "The final review");
  // Not in a Delivery: its status line and its run's start, as before.
  const out = cardOf(agent("dev", { running: true, status_text: "Fixing CI" }), new Map(), work.get("dev"));
  assert.deepEqual([out.line, out.step, out.since], ["Fixing CI", null, "2026-12-07T10:00:00Z"]);
  // A Stalled Delivery names an agent that isn't running: it's Idle, with its status line.
  const stalled = cardOf(agent("qa", { status_text: "Done" }), new Map(), work.get("qa"));
  assert.deepEqual([stalled.state, stalled.line], ["idle", "Done"]);
});

test("waiting on a review or CI: Waiting, with the ticket and what it waits on, since the wait", () => {
  const work = deliveryWork({ deliveries: [delivery({ steps: [step("busy")], waiting: [wait("dev", "review"), wait("dev2", "ci", { ticket: 981, title: "Map", since: "2026-12-07T11:50:00Z" }), wait("busy", "review")] })] as LiveDelivery[] });
  const dev = cardOf(agent("dev", { status_text: "Submitted #979" }), new Map(), work.get("dev"));
  assert.deepEqual([dev.state, dev.label, dev.line, dev.since, dev.dim], ["waiting", "Waiting", "#979 Export agent", "2026-12-07T11:10:00Z", false]);
  assert.equal(dev.step, "Waiting for review");
  const ci = cardOf(agent("dev2"), new Map(), work.get("dev2"));
  assert.deepEqual([ci.line, ci.step, ci.since], ["#981 Map", "Waiting for CI", "2026-12-07T11:50:00Z"]);
  // In a LoftFlow step: the step, with the Delivery card's words.
  const steps = deliveryWork({ deliveries: [delivery({ waiting: [wait("dev", "ci", { step: "QA + Security" }), wait("dev2", "review", { step: "Code Review" })] })] as LiveDelivery[] });
  assert.deepEqual([steps.get("dev")!.line, steps.get("dev")!.step], ["#979 Export agent", "QA + Security · waiting for CI"]);
  assert.equal(steps.get("dev2")!.step, "Code Review");
  // A run on a step comes first: it's Working on that one, not Waiting on the other.
  assert.deepEqual([work.get("busy")!.waits, cardOf(agent("busy", { running: true }), new Map(), work.get("busy")).state], [false, "working"]);
  // A server before `waiting`: nobody waits.
  assert.equal(deliveryWork({ deliveries: [{ steps: [] }] as unknown as LiveDelivery[] }).size, 0);
  assert.equal(deliveryWork(null).size, 0);
});

test("a failed run: Error, among the Needs you cards, with its status line", () => {
  const work = deliveryWork({ deliveries: [delivery({ waiting: [wait("dev", "review")] })] as LiveDelivery[] });
  const c = cardOf(agent("dev", { status: "error", status_text: "Last run failed" }), new Map(), work.get("dev"));
  assert.deepEqual([c.state, c.label, c.line, c.since, c.dim], ["error", "Error", "Last run failed", null, false], "the failure, before the ticket it waits on");
  assert.equal(stateOf(agent("a", { status: "error", running: true })), "working", "a new run after it: Working");
  const v = liveTeam([agent("idle"), agent("ask", { status: "waiting" }), agent("bad", { status: "error" }), agent("run", { running: true })], "loft");
  assert.deepEqual(v.cards.map((x) => x.agent.id), ["ask", "bad", "run", "idle"], "Error sorts with Needs you");
});

test("a Needs you card opens its Needs you item; every other card opens the chat", () => {
  const asks = pendingAsks([{ id: "p1", agent_id: "ask", status: "pending", created_at: "2026-12-07T11:20:00Z" }]);
  assert.equal(cardOf(agent("ask", { status: "waiting" }), asks).href, "/needs-you?item=permission%3Ap1", "the permission or questions it waits on");
  assert.equal(hrefOf(agent("ask2", { status: "waiting" }), "needs_you", asks), "/needs-you", "its ask not loaded yet: the list");
  assert.equal(cardOf(agent("bad", { status: "error" }), asks).href, "/agents/bad", "the failed run shows in the chat");
  for (const a of [agent("run", { running: true }), agent("idle")]) assert.equal(cardOf(a, asks).href, `/agents/${a.id}`);
});

test("lines: Working in the line colour, Needs you in the attention colour, Error in the bad one; none for Waiting or Idle", () => {
  assert.deepEqual(
    (["needs_you", "error", "working", "waiting", "idle"] as const).map((s) => LINE_TONE[s] ?? null),
    ["warn", "bad", "line", null, null],
  );
});

test("a line leaves the hub and reaches the card level, and never goes past either edge", () => {
  const d = linePath(260, 76, 520.04, 300);
  assert.equal(d, "M260 76 C403 76 377 300 520 300");
  const xs = [...d.matchAll(/(-?[\d.]+) (-?[\d.]+)/g)].map((m) => Number(m[1]));
  assert.ok(xs.every((x) => x >= 260 && x <= 520), "every point sits between the hub's edge and the card's");
});
