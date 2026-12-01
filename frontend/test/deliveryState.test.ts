import { test } from "node:test";
import assert from "node:assert/strict";
import { actionsMinutes, barSegments, ciWait, codeParts, deliveryButtons, deliveryHeader, deliveryStateLine, firstSentence, ticketRows } from "../src/lib/deliveryState.ts";

const at = (state: string, more: { stall_reason?: string | null; needs_human?: boolean; started?: boolean } = {}) =>
  deliveryStateLine({ state, started: more.started ?? true, stall_reason: more.stall_reason ?? null, needs_human: more.needs_human ?? false });

test("no line before the Delivery started", () => {
  assert.equal(at("planned", { started: false }), null);
  assert.equal(deliveryStateLine(null), null);
});

test("running, final review and done", () => {
  assert.deepEqual(at("running"), { tone: "running", text: "Running." });
  assert.equal(at("final_review")?.tone, "final");
  assert.equal(at("final_fixes")?.text, "Final review: the Dev is fixing what the Code reviewer found.");
  for (const s of ["ready", "settled", "merged"]) assert.equal(at(s)?.tone, "done", s);
});

test("a stalled Delivery says why", () => {
  assert.deepEqual(at("stalled", { stall_reason: "run_failed" }), { tone: "stalled", text: "Stalled: the run Loft woke for its step failed." });
  assert.equal(at("stalled", { stall_reason: "no_call" })?.text, "Stalled: the run Loft woke for its step ended without its call.");
  assert.equal(at("stalled", { stall_reason: "restart" })?.text, "Stalled: its run was lost when Loft restarted.");
});

test("a paused Delivery says so", () => {
  assert.deepEqual(at("paused"), { tone: "paused", text: "Paused: Loft sends no wakes until you resume it." });
});

test("a ticket or the final review waiting for the user is Needs you, over running", () => {
  assert.equal(at("running", { needs_human: true })?.tone, "needs_you");
  assert.equal(at("needs_human", { needs_human: true })?.text, "Needs you: too many rounds of changes in the final review.");
  assert.equal(at("stalled", { stall_reason: "no_call", needs_human: true })?.tone, "stalled", "a stalled one says so");
});

test("the server's state line shows as is", () => {
  const line = (state_line: { tone: string; text: string } | null) => deliveryStateLine({ state: "stalled", started: true, stall_reason: "no_call", state_line });
  assert.deepEqual(line({ tone: "stalled", text: "Stalled: reworded on the server." }), { tone: "stalled", text: "Stalled: reworded on the server." });
  assert.deepEqual(line({ tone: "needs_you", text: "Needs you." }), { tone: "needs_you", text: "Needs you." });
  assert.deepEqual(line({ tone: "blocked", text: "Blocked: a new state." }), { tone: "running", text: "Blocked: a new state." }, "an unknown tone takes running's colour");
  assert.equal(line(null), null);
  assert.equal(deliveryStateLine({ state: "planned", started: false, state_line: { tone: "running", text: "x" } }), null, "not before it started");
});

test("a Billing block links the owner's billing page", () => {
  const url = "https://github.com/organizations/octo/settings/billing";
  const state_line = { tone: "stalled", text: "Stalled: GitHub Actions is blocked by billing." };
  assert.deepEqual(deliveryStateLine({ state: "stalled", started: true, stall_reason: "billing", state_line, billing_url: url }), { ...state_line, href: url });
  assert.deepEqual(deliveryStateLine({ state: "stalled", started: true, stall_reason: "no_call", state_line, billing_url: null }), state_line, "another stall links nothing");
});

test("an older server without a state line gets today's wording", () => {
  assert.equal(at("stalled", { stall_reason: "restart" })?.text, "Stalled: its run was lost when Loft restarted.");
  assert.deepEqual(deliveryStateLine({ state: "running", started: true }), { tone: "running", text: "Running." });
});

test("Resume shows only on a stalled or paused Delivery, or a ticket or final review waiting for the user", () => {
  const card = (state: string, can_resume: boolean, started = true) => deliveryButtons({ started, can_resume }).resume;
  assert.equal(card("stalled", true), true);
  assert.equal(card("paused", true), true);
  assert.equal(card("needs_human", true), true, "the final review waits for the user");
  assert.equal(card("running", true), true, "a ticket waits for the user");
  for (const s of ["running", "final_review", "final_fixes", "ready", "settled", "merged"]) assert.equal(card(s, false), false, s);
  assert.equal(card("planned", false, false), false);
  assert.deepEqual(deliveryButtons(null), { pause: false, resume: false, reopen: false });
});

test("Reopen delivery shows only when the server says a done Delivery has new tickets", () => {
  assert.equal(deliveryButtons({ started: true, can_reopen: true }).reopen, true);
  assert.equal(deliveryButtons({ started: true, can_reopen: false }).reopen, false);
  assert.equal(deliveryButtons({ started: true }).reopen, false, "an older server says nothing");
  assert.equal(deliveryButtons({ started: false, can_reopen: true }).reopen, false);
});

test("an older server sends no flag: no button", () => {
  assert.deepEqual(deliveryButtons({ started: true }), { pause: false, resume: false, reopen: false });
});

test("Pause shows only while the Delivery runs, Resume while it's paused", () => {
  const card = (can_pause: boolean, can_resume: boolean, started = true) => deliveryButtons({ started, can_pause, can_resume });
  // As the server says for each state: running, final review and fixes pause; a paused one resumes.
  for (const s of ["running", "final_review", "final_fixes"]) assert.deepEqual(card(true, false), { pause: true, resume: false, reopen: false }, s);
  assert.deepEqual(card(false, true), { pause: false, resume: true, reopen: false }, "paused");
  assert.deepEqual(card(true, false, false), { pause: false, resume: false, reopen: false }, "not started");
});

test("waiting for CI counts from the Delivery's ci_since and links to the checks", () => {
  const now = Date.parse("2026-11-13T10:06:30Z");
  const d = { state: "running", started: true, state_line: { tone: "ci", text: "Waiting for CI on #412, #413" }, checks_url: "https://github.com/o/r/pull/9/checks", ci_since: "2026-11-13T10:00:10.5+00:00" };
  assert.deepEqual(deliveryStateLine(d, now), { tone: "ci", text: "Waiting for CI on #412, #413 · 6m 19s", href: "https://github.com/o/r/pull/9/checks" });
  // A standalone ticket sends no tickets: its card counts from ci_since all the same.
  const one = { state: "running", started: true, state_line: { tone: "ci", text: "Waiting for CI on #7" }, checks_url: "https://github.com/o/r/pull/12/checks", ci_since: "2026-11-13T10:04:00Z" };
  assert.equal(deliveryStateLine(one, now)?.text, "Waiting for CI on #7 · 2m 30s");
  assert.deepEqual(deliveryStateLine({ ...d, checks_url: null, ci_since: null }, now), { tone: "ci", text: "Waiting for CI on #412, #413" }, "no start time, no checks page: the line alone");
  assert.equal(deliveryStateLine({ ...d, ci_since: "soon" }, now)?.text, "Waiting for CI on #412, #413", "an unreadable time shows no elapsed");
  assert.equal(deliveryStateLine({ ...d, state_line: { tone: "running", text: "Running." } }, now)?.href, undefined, "only waiting for CI links");
});

test("the Actions minutes its branch spent, once started and only when the server sends them", () => {
  assert.deepEqual(actionsMinutes({ started: true, actions_minutes: 12 }), { text: "12 min of Actions" });
  assert.deepEqual(actionsMinutes({ started: true, actions_minutes: 7, actions_weighted: 28 }), { text: "7 min of Actions", title: "28 of the Included usage (macOS and Windows jobs count by their runner's price)" });
  assert.deepEqual(actionsMinutes({ started: true, actions_minutes: 7, actions_weighted: 7 }), { text: "7 min of Actions" });
  assert.deepEqual(actionsMinutes({ started: true, actions_minutes: 0 }), { text: "0 min of Actions" });
  assert.equal(actionsMinutes({ started: true, actions_minutes: null }), null);
  assert.equal(actionsMinutes({ started: true }), null);
  assert.equal(actionsMinutes({ started: false, actions_minutes: 3 }), null);
  assert.equal(actionsMinutes(null), null);
});

test("once started, the title is the state and the reason is the line without its label", () => {
  assert.deepEqual(deliveryHeader({ tone: "running", text: "Running." }), { title: "Running", reason: "" });
  assert.deepEqual(deliveryHeader({ tone: "running", text: "Running. #12 is waiting on #11." }), { title: "Running", reason: "#12 is waiting on #11." });
  assert.deepEqual(deliveryHeader({ tone: "stalled", text: "Stalled: the run Loft woke for its step failed." }), { title: "Stalled", reason: "The run Loft woke for its step failed." });
  assert.deepEqual(deliveryHeader({ tone: "paused", text: "Paused: Loft sends no wakes until you resume it." }), { title: "Paused", reason: "Loft sends no wakes until you resume it." });
  assert.deepEqual(deliveryHeader({ tone: "needs_you", text: "Needs you: a ticket had too many rounds of changes." }), { title: "Needs you", reason: "A ticket had too many rounds of changes." });
  assert.deepEqual(deliveryHeader({ tone: "final", text: "Final round: the Dev is fixing the CI that failed on the ready PR." }), { title: "Final review", reason: "The Dev is fixing the CI that failed on the ready PR." });
  assert.deepEqual(deliveryHeader({ tone: "done", text: "Done: every review passed." }), { title: "Done", reason: "Every review passed." });
  assert.deepEqual(deliveryHeader({ tone: "done", text: "Done, but tickets published since are open: Reopen delivery builds them." }), { title: "Done", reason: "Tickets published since are open: Reopen delivery builds them." });
});

test("waiting for CI has no reason; CI queued keeps its own title", () => {
  assert.deepEqual(deliveryHeader({ tone: "ci", text: "Waiting for CI on #2116, #2117 · 23h 0m" }), { title: "Waiting for CI", reason: "" });
  assert.deepEqual(deliveryHeader({ tone: "ci", text: "Waiting for CI on the ready spec PR #500 · 3m 2s" }), { title: "Waiting for CI", reason: "On the ready spec PR #500" }, "the final PR's wait still says it is the ready PR");
  assert.deepEqual(deliveryHeader({ tone: "ci", text: "CI queued, not started on #2116" }), { title: "CI queued, not started", reason: "" });
  const now = Date.parse("2026-12-01T12:00:00Z");
  assert.equal(ciWait({ ci_since: "2026-11-30T13:00:00Z" }, now), "23h 0m");
  assert.equal(ciWait({ ci_since: "soon" }, now), null);
  assert.equal(ciWait({ ci_since: null }, now), null);
});

test("an action's answer shows its first sentence, the rest behind More", () => {
  assert.deepEqual(firstSentence("Resumed spec #2114. Loft asked GitHub to re-run the failed jobs of workflow run 46400043469."), { head: "Resumed spec #2114.", rest: "Loft asked GitHub to re-run the failed jobs of workflow run 46400043469." });
  assert.deepEqual(firstSentence("Paused spec #2114."), { head: "Paused spec #2114.", rest: "" });
  assert.deepEqual(firstSentence("Resumed (e.g. run 123). Loft re-ran it."), { head: "Resumed (e.g. run 123).", rest: "Loft re-ran it." }, "e.g. isn't the end of a sentence");
  assert.deepEqual(firstSentence("Checked CI, etc. Nothing failed. More."), { head: "Checked CI, etc. Nothing failed.", rest: "More." });
  assert.deepEqual(firstSentence("Paused"), { head: "Paused", rest: "" });
});

const ticket = (number: number, state: string, more: Record<string, unknown> = {}) => ({ number, title: `T${number}`, state, skipped: "", ...more });

test("one bar segment per ticket", () => {
  const d = { tickets: [ticket(1, "closed"), ticket(2, "started", { agent_id: "a" }), ticket(3, "review", { waiting_for_ci: true }), ticket(4, "needs_human"), ticket(5, "open"), ticket(6, "elsewhere")] };
  assert.deepEqual(barSegments(d), ["done", "active", "ci", "you", "todo", "todo"]);
  assert.deepEqual(barSegments({ tickets: [ticket(1, "started")], waiting_on_you: [1] }), ["you"]);
  assert.deepEqual(barSegments(null), []);
});

test("a row per ticket in play, with who has it", () => {
  const d = {
    tickets: [ticket(1, "closed"), ticket(2, "started", { agent_id: "dev", agent_name: "Loft Dev" }), ticket(3, "review", { waiting_for_ci: true }), ticket(4, "needs_human"), ticket(5, "open"), ticket(6, "open"), ticket(7, "elsewhere"), ticket(8, "changes")],
    waiting_for_lead: [5],
  };
  const rows = ticketRows(d);
  assert.deepEqual(rows.map((r) => r.ticket.number), [2, 3, 4, 5, 8], "done, not started and skipped have no row");
  assert.deepEqual(rows.map((r) => r.who), [{ kind: "agent", id: "dev", name: "Loft Dev" }, { kind: "ci" }, { kind: "you" }, { kind: "lead" }, null]);
  assert.deepEqual(rows.map((r) => r.lead), [false, false, false, true, false]);
});

test("a warning's YAML is a block of its own; short code stays inline", () => {
  assert.deepEqual(codeParts("`CI` has no `concurrency`. Add `concurrency: { group: x, cancel-in-progress: true }`."), [
    { kind: "code", text: "CI" },
    { kind: "text", text: " has no " },
    { kind: "code", text: "concurrency" },
    { kind: "text", text: ". Add " },
    { kind: "block", text: "concurrency: { group: x, cancel-in-progress: true }" },
  ]);
});
