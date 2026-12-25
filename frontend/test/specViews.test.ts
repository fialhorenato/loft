import { test } from "node:test";
import assert from "node:assert/strict";
import { arrange, badgeText, elsewhereNote, githubProgress, ownerFact, panelBadge, specOwner, takeOverConfirm, boardIssues, deliveryOf, needsMe, parseBoard, standaloneOnStages, specMeta, specOfAgent, specRef, stageOf, ticketState, deliveryWaits, ticketsOf, withBoard, withOpen, type DeliverySummary } from "../src/lib/specViews.ts";
import type { GithubTicket, Task } from "../src/lib/api.ts";
import { specProgress } from "../src/lib/issueOrder.ts";

const spec = (o: Partial<Task> & { gh?: [string, number] }): Task =>
  ({ id: "s1", state: "open", github: o.gh ? { repo: o.gh[0], number: o.gh[1] } : null, ...o }) as unknown as Task;
const del = (o: Partial<DeliverySummary>): DeliverySummary => ({ state: "running", started: true, agent_id: null, agent_name: null, pr: null, repo: "o/r", spec: 9, spec_id: "", local: false, tickets: [], ...o });

test("a GitHub spec finds its Delivery by repo and number, a plan kept in Loft by its issue", () => {
  const a = del({ spec: 9 }), b = del({ spec: 10 }), l = del({ repo: "loft:web", spec: 1, local: true, spec_id: "s1" });
  assert.equal(deliveryOf(spec({ gh: ["o/r", 10] }), [a, b, l]), b);
  assert.equal(deliveryOf(spec({}), [a, b, l]), l);
  assert.equal(deliveryOf(spec({ gh: ["o/r", 11] }), [a, b]), null);
});

test("the stage follows the Delivery and the issue", () => {
  const open = spec({});
  assert.equal(stageOf(open, null), "planned");
  assert.equal(stageOf(open, del({ state: "planned" })), "planned");
  for (const s of ["running", "final_review", "final_fixes", "needs_human"]) assert.equal(stageOf(open, del({ state: s })), "delivery", s);
  assert.equal(stageOf(open, del({ state: "ready" })), "ready");
  assert.equal(stageOf(open, del({ state: "settled" })), "ready");
  assert.equal(stageOf(open, del({ state: "merged" })), "shipped");
  assert.equal(stageOf(spec({ state: "closed", status: "done" }), del({ state: "settled" })), "shipped", "closed as completed");
  assert.equal(stageOf(spec({ state: "closed", status: "done" }), null), "shipped");
  assert.equal(stageOf(spec({ state: "closed", status: "cancelled" }), del({ state: "ready" })), "dropped", "closed as not planned is not Shipped");
  assert.equal(stageOf(spec({ state: "closed", status: "cancelled" }), null), "dropped");
  assert.equal(stageOf(spec({ state: "closed", status: "cancelled" }), del({ state: "merged" })), "shipped", "a merged Delivery shipped, whatever the issue says");
});

test("ticket states read in words", () => {
  assert.deepEqual(ticketState({ state: "closed" }), { text: "done", tone: "good" });
  assert.equal(ticketState({ state: "needs_human" }).tone, "warn");
  assert.equal(ticketState({ state: "needs_human" }).text, "Needs you");
  assert.equal(ticketState({ state: "whatever" }).text, "open");
  assert.deepEqual(ticketState({ state: "changes" }), { text: "fixing", tone: "accent" });
  assert.equal(ticketState({ state: "review", waiting_for_ci: true }).text, "waiting for CI");
});

const task = (o: Record<string, unknown>) => ({ labels: ["spec"], state: "open", status: "inbox", parent_id: null, updated_at: "2026-01-01", github: null, ...o }) as unknown as Task;

test("a spec's tickets: its Delivery's, each with its own issue, else its sub-issues", () => {
  const s = task({ id: "s", github: { repo: "o/r", number: 9 } });
  const own = task({ id: "t10", labels: [], github: { repo: "o/r", number: 10 }, parent_id: "s" });
  const d = del({ current: { number: 10, title: "A" }, tickets: [{ number: 10, title: "A", state: "review", skipped: "", agent_id: "a1", verdicts: { qa: "pending" } }, { number: 11, title: "B", state: "open", skipped: "" }] });
  const ts = ticketsOf(s, d, [s, own]);
  assert.deepEqual(ts.map((t) => [t.number, t.taskId, t.current, t.verdicts]), [[10, "t10", true, { qa: "pending" }], [11, null, false, {}]]);
  const kid = task({ id: "k", labels: [], status: "in_progress", parent_id: "s", title: "Kid" });
  assert.deepEqual(ticketsOf(s, null, [s, kid]).map((t) => [t.title, t.state, t.taskId]), [["Kid", "started", "k"]]);
});

test("board options round-trip through the URL and keep the other params", () => {
  const p = withBoard(new URLSearchParams("project=loft&x=1"), { type: "issues", stages: ["delivery", "ready"], hideShipped: true, showDropped: true, byProject: true, sort: "progress", dense: true, needsMe: true });
  assert.equal(p.get("project"), "loft");
  assert.deepEqual(parseBoard(p), { type: "issues", stages: ["delivery", "ready"], hideShipped: true, showDropped: true, byProject: true, sort: "progress", dense: true, needsMe: true });
  assert.equal(withBoard(p, { type: "all", stages: [], hideShipped: false, showDropped: false, byProject: false, sort: "activity", dense: false, needsMe: false }).toString(), "project=loft&x=1", "defaults leave no trace");
  assert.deepEqual(parseBoard(new URLSearchParams("stage=nope,ready")).stages, ["ready"]);
});

test("the board keeps the specs the options ask for, most recent or furthest along first", () => {
  const a = task({ id: "a", updated_at: "2026-01-02", github: { repo: "o/r", number: 1 } }), b = task({ id: "b", updated_at: "2026-01-03", github: { repo: "o/r", number: 2 } }), c = task({ id: "c", state: "closed", updated_at: "2026-01-04", github: { repo: "o/r", number: 3 } });
  const ds = [del({ spec: 1, state: "ready" }), del({ spec: 2, state: "running", tickets: [{ number: 1, title: "x", state: "closed", skipped: "" }, { number: 2, title: "y", state: "open", skipped: "" }] })];
  const ids = (o: object) => arrange([a, b, c], ds, [a, b, c], { ...parseBoard(new URLSearchParams()), ...o }).map((s) => s.id);
  assert.deepEqual(ids({}), ["c", "b", "a"]);
  assert.deepEqual(ids({ hideShipped: true }), ["b", "a"]);
  assert.deepEqual(ids({ stages: ["ready"] }), ["a"]);
  assert.deepEqual(ids({ needsMe: true }), ["a"], "ready to merge needs you");
  assert.deepEqual(ids({ sort: "progress" }), ["b", "c", "a"]);
});

test("dropped specs stay off the board unless asked for, and a fork's spec and its upstream's stay two cards", () => {
  const done = task({ id: "d", state: "closed", status: "done", updated_at: "2026-01-05", github: { repo: "me/loft", number: 26 } });
  const dropped = task({ id: "x", state: "closed", status: "cancelled", updated_at: "2026-01-06", github: { repo: "me/loft", number: 83 } });
  const upstream = task({ id: "u", state: "closed", status: "done", updated_at: "2026-01-04", github: { repo: "up/loft", number: 265 } });
  const all = [done, dropped, upstream];
  const ids = (o: object) => arrange(all, [], all, { ...parseBoard(new URLSearchParams()), ...o }).map((s) => s.id);
  assert.deepEqual(ids({}), ["d", "u"], "shipped, not the dropped one");
  assert.deepEqual(ids({ showDropped: true }), ["x", "d", "u"]);
  assert.deepEqual(ids({ stages: ["shipped"], showDropped: true }), ["d", "u"]);
  assert.deepEqual(all.map(specRef), ["me/loft#26", "me/loft#83", "up/loft#265"], "each card says which repo it is");
  assert.equal(specRef(task({ project: "web" })), "Loft · web");
});

test("a spec card names its project once: next to a GitHub ref, and only in the ref of a plan kept in Loft", () => {
  assert.deepEqual(specMeta(task({ project: "web", github: { repo: "me/loft", number: 26 } })), { ref: "me/loft#26", project: "web" });
  assert.deepEqual(specMeta(task({ project: "web" })), { ref: "Loft · web", project: null }, "not twice");
  assert.deepEqual(specMeta(task({ project: "", github: { repo: "me/loft", number: 26 } })), { ref: "me/loft#26", project: null }, "no project, nothing added");
});

test("the board's open pane is in the URL, with the spec it came from, and leaves the filters alone", () => {
  const p = new URLSearchParams("view=specs&project=loft");
  assert.equal(withOpen(p, "t1").toString(), "view=specs&project=loft&open=t1");
  assert.equal(withOpen(p, "t1", "s1").toString(), "view=specs&project=loft&open=t1&up=s1");
  assert.equal(withOpen(withOpen(p, "t1", "s1"), "s1").toString(), "view=specs&project=loft&open=s1", "back to the spec drops the arrow");
  assert.equal(withOpen(withOpen(p, "t1", "s1"), null).toString(), "view=specs&project=loft", "closing leaves the board as it was");
});

test("on the board a spec is an agent's when it owns the spec or builds its Delivery", () => {
  const ds = [del({ spec: 9, agent_id: "x" }), del({ spec: 10, agent_id: "y" })];
  const delivered = spec({ gh: ["o/r", 9], agent_id: null });
  const owned = spec({ gh: ["o/r", 10], agent_id: "x" });
  const neither = spec({ gh: ["o/r", 10], agent_id: "z" });
  const none = spec({ gh: ["o/r", 11], agent_id: null });
  assert.ok(specOfAgent(delivered, ds, "x"), "no agent on the spec, but its Delivery's agent is x");
  assert.ok(specOfAgent(owned, ds, "x"), "owned by x, though y delivers it");
  assert.ok(!specOfAgent(neither, ds, "x"));
  assert.ok(!specOfAgent(none, ds, "x"));
  assert.ok([delivered, owned, neither, none].every((s) => specOfAgent(s, ds, "")), "no agent filter: every spec");
});

test("the type filter is in the URL, All being the default", () => {
  assert.equal(parseBoard(new URLSearchParams()).type, "all");
  assert.equal(parseBoard(new URLSearchParams("type=issues")).type, "issues");
  assert.equal(parseBoard(new URLSearchParams("type=nope")).type, "all");
  assert.equal(withBoard(new URLSearchParams("project=loft"), { type: "specs" }).toString(), "project=loft&type=specs");
  assert.equal(withBoard(new URLSearchParams("type=specs&project=loft"), { type: "all" }).toString(), "project=loft");
});

test("the Issues column holds the issues that are no spec and no spec's ticket, open first then the newest", () => {
  const t = (o: object) => ({ id: "x", state: "open", status: "inbox", labels: [], description: "", parent_id: null, updated_at: "2026-01-01", github: null, ...o }) as unknown as Task;
  const standalone = t({ id: "a", updated_at: "2026-01-02", github: { repo: "o/r", number: 1 } });
  const newer = t({ id: "b", updated_at: "2026-01-03" });
  const aSpec = t({ id: "s", labels: ["Spec"], github: { repo: "o/r", number: 9 } });
  const child = t({ id: "c", parent_id: "s" });
  const named = t({ id: "d", description: "## Parent\n\n#9\n" });
  const inDelivery = t({ id: "e", github: { repo: "o/r", number: 11 } });
  const done = t({ id: "f", state: "closed", status: "done", updated_at: "2026-01-09" });
  const ds = [del({ spec: 9, tickets: [{ number: 11, title: "T", state: "open", skipped: "" }] })];
  const all = [standalone, newer, aSpec, child, named, inDelivery, done];
  const o = parseBoard(new URLSearchParams());
  assert.deepEqual(boardIssues(all, ds, true, o, false).map((x) => x.id), ["b", "a"], "no specs, no spec tickets, no closed");
  assert.deepEqual(boardIssues(all, ds, true, o, true).map((x) => x.id), ["b", "a", "f"], "closed ones last");
  assert.deepEqual(boardIssues(all.map((x) => (x.id === "a" ? { ...x, status: "blocked" } : x)), ds, true, { ...o, needsMe: true }, false).map((x) => x.id), ["a"]);
  assert.deepEqual(boardIssues(all, ds, false, o, true), [], "nothing is decided before the Deliveries load, so no ticket flickers in");
  assert.deepEqual(boardIssues(all, [], true, o, false).map((x) => x.id), ["b", "a", "e"], "loaded with no Deliveries: all stay");
});

test("a standalone ticket leaves the Issues column for the stages when its Delivery starts, on GitHub or kept in Loft", () => {
  const t = (o: object) => ({ id: "x", state: "open", status: "inbox", labels: [], description: "", parent_id: null, updated_at: "2026-01-01", github: null, ...o }) as unknown as Task;
  const gh = t({ id: "g", github: { repo: "o/r", number: 5 } }), loft = t({ id: "l", project: "web" });
  const ghD = (o: Partial<DeliverySummary>) => del({ spec: 5, standalone: true, ...o });
  const loftD = (o: Partial<DeliverySummary>) => del({ repo: "loft:web", spec: 1, local: true, spec_id: "l", standalone: true, ...o });
  const o = parseBoard(new URLSearchParams());
  for (const [issue, d] of [[gh, ghD], [loft, loftD]] as const) {
    const planned = [d({ state: "planned", started: false })];
    assert.ok(!standaloneOnStages(issue, planned), "not started: still an issue");
    assert.deepEqual(boardIssues([issue], planned, true, o, false), [issue]);
    const running = [d({ state: "running" })];
    assert.ok(standaloneOnStages(issue, running));
    assert.deepEqual(boardIssues([issue], running, true, o, false), [], "on the stages, so out of Issues in the same step");
    assert.equal(stageOf(issue, running[0]), "delivery");
    assert.equal(stageOf(issue, d({ state: "ready" })), "ready");
    assert.equal(stageOf(issue, d({ state: "settled" })), "ready");
    assert.equal(stageOf(issue, d({ state: "merged" })), "shipped");
    assert.equal(stageOf({ ...issue, state: "closed", status: "done" }, d({ state: "merged" })), "shipped");
    // Its card is a ticket's: no tickets of its own to list or count.
    assert.deepEqual(ticketsOf(issue, running[0], [issue]), []);
    assert.equal(specProgress(issue, [issue]), null);
  }
  assert.ok(!standaloneOnStages(gh, [del({ spec: 5, state: "running" })]), "a spec's Delivery numbered like it isn't its own");
});

test("a standalone ticket's badge reads the same suffixes as a spec's, Needs you from its Delivery", () => {
  const one = (o: Partial<DeliverySummary>) => del({ spec: 5, standalone: true, ...o });
  assert.equal(badgeText("delivery", one({ state_line: { tone: "ci", text: "Waiting for CI on #5" } })), "Waiting for CI");
  assert.equal(badgeText("delivery", one({ needs_human: true, state_line: { tone: "needs_you", text: "Needs you: a ticket had too many rounds of changes." } })), "In Delivery · Needs you");
  assert.equal(badgeText("delivery", one({ state: "final_fixes" })), "In Delivery · fixing");
  assert.ok(needsMe("delivery", one({ needs_human: true })));
  assert.ok(!needsMe("delivery", one({})));
  assert.equal(badgeText("delivery", del({ needs_human: true })), "In Delivery", "a spec's ticket that needs you shows on the ticket, as before");
});

test("a ticket in review whose reviewers all passed reads waiting for CI", () => {
  assert.deepEqual(ticketState({ state: "review", waiting_for_ci: true }), { text: "waiting for CI", tone: "accent" });
  assert.equal(ticketState({ state: "review" }).text, "in review");
  assert.equal(ticketState({ state: "started", waiting_for_ci: true }).text, "building", "only a ticket in review waits for CI");
  const s = task({ id: "s", github: { repo: "o/r", number: 9 } });
  const d = del({ tickets: [{ number: 10, title: "A", state: "review", skipped: "", agent_id: null, waiting_for_ci: true, ci_since: "2026-11-13T10:00:00Z", verdicts: { qa: "pass", ci: "pending" } }] });
  assert.deepEqual(ticketsOf(s, d, [s]).map((t) => [t.waiting_for_ci, t.current, t.agentId]), [[true, false, null]]);
});

test("the spec card badge reads Waiting for CI when only CI is left", () => {
  const ci = { tone: "ci", text: "Waiting for CI on #10" };
  assert.equal(badgeText("delivery", del({ state_line: ci })), "Waiting for CI");
  assert.equal(badgeText("delivery", del({ state_line: { tone: "running", text: "Running." } })), "In Delivery", "an agent is at work on another ticket");
  assert.equal(badgeText("delivery", del({ state: "final_review", state_line: { tone: "final", text: "Final review" } })), "In Delivery · final review");
  assert.equal(badgeText("delivery", del({ state: "needs_human" })), "In Delivery · Needs you");
  assert.equal(badgeText("ready", del({ state: "ready", state_line: ci })), "Ready to merge", "only while In Delivery");
  assert.equal(badgeText("planned", null), "Planned");
});

test("an open ticket waiting on another spec's ticket says which", () => {
  assert.deepEqual(ticketState({ state: "open", waiting_on: ["o/ext#9", "o/ext#10"] }), { text: "waiting on o/ext#9, o/ext#10", tone: "warn" });
  assert.equal(ticketState({ state: "open", waiting_on: [] }).text, "open");
  assert.equal(ticketState({ state: "started", waiting_on: ["o/ext#9"] }).text, "building");
});

test("a ticket in a LoftFlow step names it, then its state only when that adds something", () => {
  const at = (state: string, step: string | null, more: object = {}) => ticketState({ state, step, ...more });
  assert.deepEqual(at("started", "Build"), { text: "Build", tone: "accent" });
  assert.deepEqual(at("changes", "Build"), { text: "Build · fixing", tone: "accent" });
  assert.deepEqual(at("started", "Build", { waiting: "waiting on #3: needs its API." }), { text: "Build · waiting", tone: "muted" });
  assert.deepEqual(at("review", "QA + Security"), { text: "QA + Security", tone: "accent" });
  assert.deepEqual(at("review", "QA + Security", { waiting_for_ci: true }), { text: "QA + Security · waiting for CI", tone: "accent" });
  assert.deepEqual(at("review", "Code Review"), { text: "Code Review", tone: "accent" });
  assert.deepEqual(at("open", "Design"), { text: "Design · waiting for your mockup approval", tone: "muted" });
  // Done and Needs you read as today; no step reads as today.
  assert.deepEqual(at("closed", "QA + Security"), { text: "done", tone: "good" });
  assert.deepEqual(at("needs_human", "Build"), { text: "Needs you", tone: "warn" });
  assert.deepEqual(at("started", null), { text: "building", tone: "accent" });
  // The board's tickets carry the step from the Delivery.
  const s = task({ id: "s", github: { repo: "o/r", number: 9 } });
  const d = del({ tickets: [{ number: 10, title: "A", state: "review", skipped: "", step: "QA + Security" }] });
  assert.deepEqual(ticketsOf(s, d, [s]).map((t) => ticketState(t).text), ["QA + Security"]);
});

test("one state for every ticket, whichever page asks", () => {
  const at = (state: string, more: object = {}) => ticketState({ state, ...more });
  assert.deepEqual(at("open"), { text: "open", tone: "muted" });
  assert.deepEqual(at("started"), { text: "building", tone: "accent" });
  assert.deepEqual(at("review"), { text: "in review", tone: "accent" });
  assert.deepEqual(at("changes"), { text: "fixing", tone: "accent" });
  assert.deepEqual(at("review", { waiting_for_ci: true }), { text: "waiting for CI", tone: "accent" });
  assert.deepEqual(at("needs_human"), { text: "Needs you", tone: "warn" });
  assert.deepEqual(at("closing"), { text: "closing", tone: "accent" });
  assert.deepEqual(at("closed"), { text: "done", tone: "good" });
  assert.deepEqual(at("started", { waiting: "the lead" }), { text: "waiting", tone: "muted" }, "a Dev's own wait");
  assert.equal(at("closed", { waiting: "stale" }).text, "done");
});

test("the waiting lines read Needs you for the user and Waiting for the Lead", () => {
  assert.deepEqual(deliveryWaits({ waiting_on_you: [4, 7], waiting_for_lead: [9] }), [{ text: "Needs you: #4, #7", tone: "warn" }, { text: "Waiting for the Lead: #9", tone: "muted" }]);
  assert.deepEqual(deliveryWaits({ waiting_on_you: [] }), []);
  assert.deepEqual(deliveryWaits(null), []);
  // UI tickets held back by the LoftFlow's Design step.
  const tickets = [{ number: 41, step: "Design" }, { number: 42, step: "Build" }, { number: 43, step: "Design" }];
  assert.deepEqual(deliveryWaits({ waiting_for_lead: [42], tickets }), [{ text: "Waiting for the Lead: #42", tone: "muted" }, { text: "Waiting for the design: #41, #43", tone: "muted" }]);
});

test("a ready ticket the Lead hasn't assigned yet waits for the Lead", () => {
  assert.deepEqual(ticketState({ state: "open", waiting_for_lead: true }), { text: "waiting for the Lead", tone: "muted" });
  assert.equal(ticketState({ state: "started", waiting_for_lead: true }).text, "building");
  const s = spec({ gh: ["o/r", 9] });
  const d = del({ waiting_for_lead: [5], tickets: [{ number: 5, title: "t", state: "open", skipped: "" }, { number: 6, title: "u", state: "open", skipped: "" }] });
  assert.deepEqual(ticketsOf(s, d, [s]).map((t) => t.waiting_for_lead), [true, false]);
});

test("the spec panel's badge is the stage, and while In Delivery the Delivery card's title and tone", () => {
  const s = spec({ gh: ["o/r", 9] });
  const at = (d: DeliverySummary | null, sp = s) => panelBadge(stageOf(sp, d), d);
  assert.deepEqual(at(null), { text: "Not started", tone: "muted", live: false });
  assert.deepEqual(at(del({ state: "planned", started: false })), { text: "Not started", tone: "muted", live: false });
  assert.deepEqual(at(del({ state_line: { tone: "running", text: "Running." } })), { text: "Running", tone: "accent", live: true });
  assert.deepEqual(at(del({ state_line: { tone: "ci", text: "Waiting for CI on #4" } })), { text: "Waiting for CI", tone: "accent", live: false });
  assert.deepEqual(at(del({ state: "stalled", state_line: { tone: "stalled", text: "Stalled: x." } })), { text: "Stalled", tone: "bad", live: false });
  assert.deepEqual(at(del({ state: "paused", state_line: { tone: "paused", text: "Paused: x." } })), { text: "Paused", tone: "muted", live: false });
  assert.deepEqual(at(del({ state: "needs_human", state_line: { tone: "needs_you", text: "Needs you: x." } })), { text: "Needs you", tone: "warn", live: false });
  assert.deepEqual(at(del({ state: "final_review", state_line: { tone: "final", text: "Final review: x." } })), { text: "Final review", tone: "accent", live: false });
  assert.deepEqual(at(del({ state: "ready", state_line: { tone: "done", text: "Done: x." } })), { text: "Ready to merge", tone: "warn", live: false });
  assert.deepEqual(at(del({ state: "settled" })), { text: "Ready to merge", tone: "warn", live: false });
  assert.deepEqual(at(del({ state: "merged" })), { text: "Done", tone: "good", live: false });
  assert.deepEqual(at(null, spec({ state: "closed", status: "cancelled" })), { text: "Dropped", tone: "muted", live: false });
});

test("a ticket built elsewhere says why under its row, and carries its reason from the Delivery", () => {
  assert.equal(elsewhereNote("has its own open PR #12"), "Has its own open PR #12: it counts as done when it closes.");
  const s = spec({ gh: ["o/r", 9] });
  const d = del({ tickets: [{ number: 5, title: "b", state: "elsewhere", skipped: "is labelled in-progress" }] });
  assert.equal(ticketsOf(s, d, [s])[0].skipped, "is labelled in-progress");
});

test("who delivers a spec: you as before, nobody (open, Start makes you its Owner), or someone else, whose Loft delivers it", () => {
  assert.deepEqual(specOwner({ owner: "octo-me", owner_is_you: true }), { kind: "yours" });
  assert.deepEqual(specOwner({ owner: null, owner_is_you: false }), { kind: "open" });
  assert.deepEqual(specOwner({ owner: "octo-mate", owner_is_you: false }), { kind: "other", login: "octo-mate" });
  // Not known yet (not read, or an older server): the panel stays as it was.
  assert.equal(specOwner(undefined), null);
  assert.equal(specOwner(null), null);
  assert.equal(specOwner({}), null);
  // The chat's issue card says the same as the panel.
  assert.equal(ownerFact({ kind: "other", login: "octo-mate" }), "Delivered by @octo-mate");
  assert.equal(ownerFact({ kind: "open" }), "Open to the team");
  assert.equal(ownerFact({ kind: "yours" }), null);
  assert.equal(ownerFact(null), null);
});

test("a spec someone else owns counts its tickets on GitHub: closed is done, in-progress is in progress, with its Owner in the who column", () => {
  // 14 tickets, 3 closed on GitHub and #44 being built in the Owner's Loft.
  const tickets: GithubTicket[] = Array.from({ length: 14 }, (_, i) => ({ number: 41 + i, title: `Ticket ${41 + i}`, state: i < 3 ? "closed" : i === 3 ? "in_progress" : "open" }));
  const g = githubProgress("octo-mate", tickets);
  assert.deepEqual([g.done, g.total], [3, 14]);
  assert.deepEqual(g.segments.slice(0, 5), ["done", "done", "done", "active", "todo"]);
  // The state stays short, so a long login can't push the row past a phone's panel; the login has its own column.
  assert.deepEqual(g.rows.slice(2, 5).map((r) => [r.number, r.text, r.tone, r.owner]), [[43, "done", "good", null], [44, "in progress", "accent", "octo-mate"], [45, "open", "muted", null]]);
  assert.deepEqual(githubProgress("octo-mate", []), { done: 0, total: 0, segments: [], rows: [] });
});

test("Take over's confirmation says who delivers the spec today and that only its open tickets move", () => {
  const tickets: GithubTicket[] = Array.from({ length: 14 }, (_, i) => ({ number: 41 + i, title: `Ticket ${41 + i}`, state: i < 3 ? "closed" : i === 3 ? "in_progress" : "open" }));
  const c = takeOverConfirm("octo-mate", tickets, false);
  assert.equal(c.text, "@octo-mate delivers this spec today. Take over makes you its Owner on GitHub, and of its 11 open tickets, so this Loft delivers it and theirs pauses its Delivery. The 3 done tickets stay as they are.");
  assert.equal(c.mockups, null);
  // One of each, none, or tickets GitHub didn't give.
  assert.match(takeOverConfirm("octo-mate", [tickets[0], tickets[5]], undefined).text, /, and of its open ticket, so .* The done ticket stays as it is\.$/);
  assert.match(takeOverConfirm("octo-mate", [], undefined).text, /Owner on GitHub, so this Loft/);
  assert.match(takeOverConfirm("octo-mate", undefined, undefined).text, /, and of its open tickets, so this Loft delivers it and theirs pauses its Delivery\.$/);
});

test("Take over's confirmation counts only the open tickets in the spec's repo and names those in another repo, which keep their Owner", () => {
  const tickets: GithubTicket[] = [
    { number: 81, title: "Done", state: "closed" },
    { number: 82, title: "Here", state: "open" },
    { number: 83, title: "Agent", state: "open", repo: "octo/agent" },
  ];
  assert.equal(takeOverConfirm("octo-mate", tickets, false).text, "@octo-mate delivers this spec today. Take over makes you its Owner on GitHub, and of its open ticket, so this Loft delivers it and theirs pauses its Delivery. octo/agent#83 is in another repo, so it keeps its Owner. The done ticket stays as it is.");
  // Several elsewhere, none here; a closed one elsewhere is just done.
  const away: GithubTicket[] = [
    { number: 83, title: "Agent", state: "in_progress", repo: "octo/agent" },
    { number: 9, title: "Docs", state: "open", repo: "octo/docs" },
    { number: 84, title: "Old", state: "closed", repo: "octo/agent" },
  ];
  assert.equal(takeOverConfirm("octo-mate", away, false).text, "@octo-mate delivers this spec today. Take over makes you its Owner on GitHub, so this Loft delivers it and theirs pauses its Delivery. octo/agent#83 and octo/docs#9 are in other repos, so they keep their Owner. The done ticket stays as it is.");
});

test("Take over's confirmation warns when the spec's UI grill left its mockups in another Loft", () => {
  const c = takeOverConfirm("octo-mate", [], true);
  assert.equal(c.mockups, "Its UI grill ran in another Loft, which keeps its spec mockups: the Designer and the Dev here get its UI section as text only.");
});
