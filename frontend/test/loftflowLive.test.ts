// LoftFlow Live (#1034): a ticket's thread and what each node says come from its log and the runs on it now, and the
// card (in jsdom, `api` stubbed) shows Live beside the graph, kept live, opening on the ticket list on a phone.
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { JSDOM } from "jsdom";
import { createServer, type ViteDevServer } from "vite";
import { act, createElement as h, type ReactNode } from "react";
import { chipsByRole, eventWords, liveTickets, nodeStates, roundOf, thread, ticketTone, ticketWord, type LiveTicket, type ThreadLine } from "../src/lib/loftflowLive.ts";
import type { LiveDelivery } from "../src/lib/liveWork.ts";
import type { FlowStep, LoftFlowView } from "../src/lib/loftflow.ts";

const dom = new JSDOM("<!doctype html><body></body>", { url: "http://localhost/projects/loft", pretendToBeVisual: true });
Object.assign(globalThis, { window: dom.window, document: dom.window.document, IS_REACT_ACT_ENVIRONMENT: true });
for (const k of ["HTMLElement", "Node", "Event", "MouseEvent", "KeyboardEvent", "requestAnimationFrame"]) Object.assign(globalThis, { [k]: (dom.window as any)[k] });
// jsdom has no layout: the canvas is `width` wide; `md` and `xl` are the two media queries the card reads.
let width = 1000;
let md = true;
let xl = true;
Object.defineProperty(dom.window.HTMLElement.prototype, "clientWidth", { get: () => width });
const matchMedia = (q: string) => ({ matches: q.includes("80rem") ? xl : q.includes("48rem") ? md : false, media: q, addEventListener() {}, removeEventListener() {} });
Object.assign(dom.window, { matchMedia });
let stream: { onopen: (() => void) | null; onmessage: ((m: { data: string }) => void) | null } | null = null;
Object.assign(globalThis, {
  matchMedia,
  ResizeObserver: class { observe() {} unobserve() {} disconnect() {} },
  EventSource: class {
    onopen: (() => void) | null = null;
    onmessage: ((m: { data: string }) => void) | null = null;
    constructor() {
      stream = this;
      setTimeout(() => this.onopen?.(), 0);
    }
    addEventListener() {}
    removeEventListener() {}
    close() {}
  },
});
globalThis.fetch = (async (url: string) => (url.includes("/api/agents") ? new Response("[]") : new Promise(() => {}))) as typeof fetch;

const ago = (m: number) => new Date(Date.now() - m * 60_000).toISOString();
const STEPS: FlowStep[] = [
  { kind: "design", roles: [{ role: "designer", label: "ui" }], on: false },
  { kind: "build", roles: [{ role: "dev" }], on: true },
  { kind: "check", roles: [{ role: "qa" }, { role: "security" }, { role: "designer", label: "ui" }], on: true },
  { kind: "final_review", roles: [{ role: "code_reviewer" }], on: true },
];
const agent = (id: string, name: string, ids = [id]) => ({ id, ids, name, avatar: { svg: "<svg/>" } });
const ROLES: LoftFlowView["roles"] = [
  { role: "dev", label: "Dev", agent: agent("d", "Forge") },
  // Two QA agents: Live finds a run's role by either.
  { role: "qa", label: "QA", agent: agent("q", "Probe, Probe 2", ["q", "q2"]) },
  { role: "security", label: "Security", agent: agent("x", "Lock") },
  { role: "designer", label: "Designer", agent: agent("s", "Sketch") },
  { role: "code_reviewer", label: "Code reviewer", agent: agent("r", "Reader") },
];
const roleOf = (id: string) => ROLES.find((r) => r.agent?.ids.includes(id))?.role ?? null;
const run = (id: string, ticket: number, since: string) => ({ agent_id: id, agent_name: id, ticket, title: null, what: null, step: null, since });

// #35 in its second round: QA asked for changes, the Dev fixed it, QA and Security check it again now. #41 is being
// built. #38 passed in one round. #44 isn't started.
const T35 = {
  number: 35, title: "Login redirect", state: "review", skipped: "", step: "QA + Security", rounds: 1, reviewers: ["qa", "security"],
  log: [
    { at: ago(70), by: "dev", what: "built" },
    { at: ago(66), by: "security", what: "pass" },
    { at: ago(64), by: "qa", what: "changes", note: "Redirect loops when the session has expired." },
    { at: ago(55), by: "dev", what: "fixed" },
  ],
};
const DELIVERY = (over: Partial<LiveDelivery> = {}): LiveDelivery => ({
  state: "running", started: true, under_way: true, agent_id: "d", agent_name: "Forge", pr: 7, repo: "o/loft", spec: 30, standalone: false, title: "Spec", issue_id: null, project: "loft", created_at: ago(90),
  tickets: [
    T35,
    { number: 41, title: "Dark mode toggle", state: "started", skipped: "", step: "Build", rounds: 0, log: [] },
    { number: 38, title: "Export CSV", state: "closed", skipped: "", rounds: 0, log: [{ at: ago(80), by: "dev", what: "built" }, { at: ago(75), by: "qa", what: "pass" }, { at: ago(74), by: "ci", what: "pass" }] },
    { number: 44, title: "Later", state: "open", skipped: "" },
  ],
  // QA's run is its second agent's.
  steps: [run("q2", 35, ago(2)), run("x", 35, ago(1)), run("d", 41, ago(12))],
  ...over,
});

const ticket = (n: number): LiveTicket => {
  const t = liveTickets([DELIVERY()], "loft");
  return [...t.moving, ...t.finished].find((x) => x.number === n)!;
};

test("the tickets in Delivery: moving now in order, finished last first, none not started, none of another project", () => {
  const t = liveTickets([DELIVERY(), DELIVERY({ project: "other" })], "loft");
  assert.deepEqual(t.moving.map((x) => x.number), [35, 41]);
  assert.deepEqual(t.finished.map((x) => x.number), [38]);
  assert.deepEqual([ticketWord(t.moving[0]), ticketWord(t.moving[1]), ticketWord(t.finished[0])], ["QA + Security", "Build", "Closed"]);
  assert.deepEqual(ticket(35).runs.map((r) => r.agent_id), ["q2", "x"]);
});

test("a ticket's thread: its log in rounds, the loop back to the Dev after changes, then what runs on it now", () => {
  const lines = thread(ticket(35), roleOf);
  assert.deepEqual(
    lines.map((l) => (l.kind === "event" ? `${l.by} ${l.what}` : l.kind === "round" ? `Round ${l.n}` : l.kind === "now" ? `now ${l.by}` : l.kind)),
    ["Round 1", "dev built", "security pass", "qa changes", "loop", "Round 2", "dev fixed", "now qa", "now security"],
  );
  const took = lines.flatMap((l) => (l.kind === "event" ? [l.took === null ? null : Math.round(l.took / 60_000)] : []));
  assert.deepEqual(took, [null, 4, 6, 9], "a verdict from the submit, a fix from the changes it answers");
  assert.deepEqual(thread(ticket(38), roleOf).map((l) => l.kind).slice(-1), ["done"]);
  const ci = { ...ticket(35), runs: [], ci: ago(3) };
  assert.equal(thread(ci, roleOf).at(-1)!.kind, "ci");
});

test("each node's state: now, the runs at work and the round's verdicts; at a line of the thread, that moment", () => {
  const CHECKS = ["qa", "security", "designer"];
  const now = nodeStates(ticket(35), roleOf, null, CHECKS);
  assert.deepEqual(Object.fromEntries([...now].map(([r, s]) => [r, `${s.tone} ${s.what}`])), { dev: "ok fixed", security: "run working", qa: "run working", designer: "skip skipped" });
  const then = nodeStates(ticket(35), roleOf, 2, CHECKS);
  assert.deepEqual(Object.fromEntries([...then].map(([r, s]) => [r, `${s.tone} ${s.what}`])), { dev: "ok built", security: "ok pass", qa: "fail changes", designer: "skip skipped" });
  // Skipped follows who checks the ticket, not the role: a Designer that checks it is to come, a Security that doesn't is skipped.
  const states = (reviewers: string[] | null) => Object.fromEntries([...nodeStates({ ...ticket(35), runs: [], reviewers }, roleOf, null, CHECKS)].filter(([, s]) => s.tone === "skip").map(([r]) => [r, true]));
  assert.deepEqual(states(["qa", "security", "designer"]), {}, "a Designer that checks it isn't skipped");
  assert.deepEqual(states(["qa"]), { security: true, designer: true }, "only QA checks it");
  assert.deepEqual(Object.keys(Object.fromEntries([...nodeStates({ ...ticket(41), runs: [], reviewers: ["qa", "designer"] }, roleOf, null, CHECKS)].filter(([, s]) => s.tone === "skip"))), ["security"], "Security on a label this ticket lacks");
  assert.deepEqual(states(null), {}, "not sent: nothing reads skipped");
  assert.deepEqual(Object.fromEntries(chipsByRole([ticket(35), ticket(41)], roleOf)), { qa: [35], security: [35], dev: [41] });
});

const said = (l: ThreadLine) => (l.kind === "event" ? `${l.by} ${l.what}` : l.kind === "round" ? `Round ${l.n}` : l.kind === "wait" ? `wait ${l.word}` : l.kind === "loop" ? `loop${l.toYou ? " to you" : ""}` : l.kind);

test("a ticket nobody is on ends on what it waits for; one with too many rounds goes to you, not back to the Dev", () => {
  const checks = { ...ticket(35), runs: [] };
  assert.deepEqual(thread(checks, roleOf).slice(-2).map(said), ["dev fixed", "wait Waiting for QA + Security"]);
  assert.deepEqual([ticketWord(checks), ticketTone(checks)], ["Waiting for QA + Security", "waiting"]);
  const back = { ...ticket(35), state: "changes", runs: [], log: T35.log.slice(0, 3) };
  assert.deepEqual(thread(back, roleOf).slice(-3).map(said), ["loop", "Round 2", "wait Waiting for the Dev"]);
  const fresh = { ...ticket(41), runs: [] };
  assert.deepEqual(thread(fresh, roleOf).map(said), ["Round 1", "wait Waiting for the Dev"], "no log, nobody on it");

  const you = { ...ticket(35), state: "needs_human", rounds: 2, runs: [], log: [...T35.log, { at: ago(1), by: "qa", what: "changes", note: "Still loops." }] };
  assert.deepEqual(thread(you, roleOf).map(said), ["Round 1", "dev built", "security pass", "qa changes", "loop", "Round 2", "dev fixed", "qa changes", "loop to you"]);
  assert.deepEqual([ticketWord(you), ticketTone(you)], ["Waits for you", "you"]);
  assert.equal(roundOf(you), "Round 2", "the round it was sent to you in, as its thread ends, not a round that never started");
  assert.equal(roundOf(ticket(35)), "Round 2");
  assert.equal(ticketTone(ticket(35)), "moving");
  assert.deepEqual([eventWords("ci", "pass"), eventWords("ci", "fail")], ["Passed", "Failed"], "the CI's tag names it");
});

test("a resumed ticket keeps its rounds from its log: the Dev's next submit starts a round and clears the old checks", () => {
  // Resumed after 3 rounds of changes: the Delivery counts its rounds from 0 again, and before the fix it logged "built".
  const log = [
    { at: ago(60), by: "dev", what: "built" },
    { at: ago(55), by: "qa", what: "changes" },
    { at: ago(50), by: "dev", what: "fixed" },
    { at: ago(45), by: "qa", what: "changes" },
    { at: ago(40), by: "dev", what: "fixed" },
    { at: ago(35), by: "qa", what: "changes" },
    { at: ago(5), by: "dev", what: "built" },
  ];
  const [t] = liveTickets([DELIVERY({ tickets: [{ ...T35, rounds: 0, log }], steps: [] })], "loft").moving;
  assert.equal(roundOf(t), "Round 4");
  assert.deepEqual(thread(t, roleOf).filter((l) => l.kind === "round").map(said).at(-1), "Round 4", "the list and the thread agree");
  assert.deepEqual(Object.fromEntries([...nodeStates(t, roleOf)].map(([r, s]) => [r, s.what])), { dev: "built" }, "QA's old changes cleared");
});

test("every agent of a role is that role on the graph; an agent in no role isn't called the Dev", () => {
  const t = { ...ticket(35), runs: [run("q2", 35, ago(2)), run("stranger", 35, ago(1))] };
  assert.deepEqual(thread(t, roleOf).filter((l) => l.kind === "now").map((l) => (l.kind === "now" ? l.by : "")), ["qa", null]);
  assert.equal(nodeStates(t, roleOf).get("qa")?.tone, "run");
  assert.deepEqual(Object.fromEntries(chipsByRole([t], roleOf)), { qa: [35] });
});

let vite: ViteDevServer;
let api: any;
let LoftFlowCard: (p: { project: string }) => ReactNode;
let MemoryRouter: any;
let createRoot: typeof import("react-dom/client").createRoot;
before(async () => {
  ({ createRoot } = await import("react-dom/client"));
  vite = await createServer({ logLevel: "silent", appType: "custom", server: { middlewareMode: true, hmr: false } });
  ({ api } = await vite.ssrLoadModule("/src/lib/api.ts"));
  ({ LoftFlowCard } = await vite.ssrLoadModule("/src/components/LoftFlowCard.tsx"));
  ({ MemoryRouter } = await vite.ssrLoadModule("/test/withRouter.ts"));
  api.loftflow = async () => ({ project: "loft", flow: { steps: STEPS }, default: true, log: [], roles: ROLES });
  api.needsYouList = async () => ({ items: [] });
});
after(() => (vite.close(), dom.window.close()));

let work: { deliveries: LiveDelivery[]; outside: []; idle: [] } = { deliveries: [DELIVERY()], outside: [], idle: [] };
const settle = () => act(() => new Promise((r) => setTimeout(r, 50)));
async function render() {
  api.liveWork = async () => work;
  const div = document.body.appendChild(document.createElement("div"));
  const root = createRoot(div);
  await act(async () => root.render(h(MemoryRouter, null, h(LoftFlowCard, { project: "loft" }))));
  await settle();
  return { div, unmount: () => act(() => (root.unmount(), div.remove())) };
}
const all = (sel: string) => [...document.body.querySelectorAll(sel)];
const text = (el: Element) => el.textContent!.replace(/\s+/g, " ").trim();
const button = (label: string) => all("button").find((b) => (b.getAttribute("aria-label") ?? text(b)) === label)!;
const click = async (el: Element) => (await act(async () => void el.dispatchEvent(new MouseEvent("click", { bubbles: true }))), await settle());
const node = (role: string) => all('ol[aria-label="LoftFlow"] [role="group"]').find((n) => n.getAttribute("aria-label")!.startsWith(role))!;

test("Live at xl: nodes say which tickets their agent is on, a ticket's nodes say what each did with a running clock, its thread replays a moment, and new work shows without a reload", async () => {
  (width = 1000), (md = true), (xl = true);
  work = { deliveries: [DELIVERY()], outside: [], idle: [] };
  const { div, unmount } = await render();
  try {
  await click(button("Live"));
  assert.equal(button("Live").getAttribute("aria-pressed"), "true");
  assert.equal(text(node("Dev")).replace(/^Dev/, ""), "#41");
  assert.equal(node("QA").getAttribute("aria-label"), "QA, Probe, Probe 2, on #35");
  assert.ok(node("Security").className.includes("border-accent"), "at work: the accent border");
  assert.match(text(div), /Moving now#35 Login redirectQA \+ Security· Round 2 · 1h#41 Dark mode toggleBuild· Round 1Finished#38 Export CSV✓Closed· 1 round · 1h/);

  await click(button("#35 Login redirect"));
  assert.match(text(node("QA")), /^QAWorking · \d+m \d+s$/, "QA's run, with its clock");
  assert.equal(text(node("Dev")), "DevFixed it · 9m");
  assert.ok(node("Dev").className.includes("border-good"));
  assert.equal(text(node("Code reviewer")), "Code reviewerReads the whole change", "not reached yet");
  assert.equal(text(node("Designer, Sketch")), "DesignerSkipped", "the Designer doesn't check this ticket");
  assert.ok(node("Designer, Sketch").className.includes("opacity-55"));
  const rounds = div.querySelector('ol[aria-label="Rounds"]')!;
  assert.deepEqual([...rounds.children].map(text).map((l) => l.replace(/\d+m \d+s$/, "<clock>")), [
    "Round 1",
    "✓DevBuilt it",
    "✓SecurityPassed4m",
    "✗QAAsked for changes6mRedirect loops when the session has expired.",
    "↩Back to the Dev. Every check runs again.",
    "Round 2 · now",
    "✓DevFixed it9m",
    "✻QAWorking<clock>",
    "✻SecurityWorking<clock>",
  ]);
  assert.match(text(div), /Sent back 1× on this ticket\. Every check ran again\./);

  // The moment QA asked for changes: its node lit red, the Dev's first build, the lines after it dimmed.
  await click(all("button").find((b) => text(b).startsWith("✗QA"))!);
  assert.equal(text(node("QA")), "QAAsked for changes");
  assert.ok(node("QA").className.includes("border-bad") && node("QA").className.includes("ring-4"), "its node lit");
  assert.equal(text(node("Dev")), "DevBuilt it");
  assert.ok(all("button").find((b) => text(b).startsWith("✓DevFixed"))!.className.includes("opacity-40"));
  await click(all("button").find((b) => text(b).startsWith("✻QA"))!);
  assert.match(text(node("QA")), /Working/, "the last line goes back to now");

  // QA passes and the Code reviewer starts: a Delivery event reads Live work again.
  work = { deliveries: [DELIVERY({ tickets: [{ ...T35, step: "Code Review", log: [...T35.log, { at: ago(1), by: "qa", what: "pass" }, { at: ago(1), by: "security", what: "pass" }] }], steps: [run("r", 35, ago(0.5))] })], outside: [], idle: [] };
  await act(async () => stream!.onmessage!({ data: JSON.stringify({ type: "delivery" }) }));
  await act(() => new Promise((r) => setTimeout(r, 500)));
  assert.match(text(node("QA")), /^QAPassed · \d+m$/);
  assert.match(text(node("Code reviewer")), /Working · \d+s/);
  } finally {
    await unmount();
  }
});

test("Live on a phone opens on the ticket list; a ticket shows its graph and thread with a way back; no sideways overflow at 320", async () => {
  (width = 320), (md = false), (xl = false);
  work = { deliveries: [DELIVERY()], outside: [], idle: [] };
  const { div, unmount } = await render();
  try {
  await click(button("Live"));
  assert.equal(div.querySelector('ol[aria-label="LoftFlow"]'), null, "no graph on the list");
  assert.equal(div.querySelector('[aria-label="Tickets"]'), null, "no chips on a phone");
  assert.deepEqual(all("section[aria-label='Moving now'] li, section[aria-label='Finished'] li").map((li) => text(li.querySelector("b")!)), ["#35 Login redirect", "#41 Dark mode toggle", "#38 Export CSV"]);
  await click(all("button").find((b) => text(b).startsWith("#35 Login redirect"))!);
  assert.ok(div.querySelector('ol[aria-label="LoftFlow"]'), "its graph");
  assert.ok(div.querySelector('ol[aria-label="Rounds"]'), "its thread");
  assert.ok(Number.parseFloat((div.querySelector('ol[aria-label="LoftFlow"]')!.parentElement as HTMLElement).style.minHeight) > 0);
  const right = all('ol[aria-label="LoftFlow"] [role="group"]').map((n) => Number.parseFloat((n as HTMLElement).style.left) + Number.parseFloat((n as HTMLElement).style.width));
  assert.ok(Math.max(...right) <= 320, "every node inside 320");
  // The graph is above the thread, off screen: a tapped line scrolls its lit node into view.
  const shown = watchScroll(-600);
  await click(all("button").find((b) => text(b).startsWith("✗QA"))!);
  assert.equal(shown.at(-1)?.getAttribute("aria-label")?.startsWith("QA"), true, "QA's node, lit");
  assert.ok(shown.at(-1)!.hasAttribute("data-lit"));
  unwatchScroll();
  await click(button("All tickets"));
  assert.equal(div.querySelector('ol[aria-label="LoftFlow"]'), null);
  } finally {
    await unmount();
  }
});

// Records what scrolls into view, every element `top` px from the top of the window (jsdom has no layout).
function watchScroll(top: number) {
  const shown: Element[] = [];
  const proto = dom.window.HTMLElement.prototype as any;
  proto.scrollIntoView = function (this: Element) { shown.push(this); };
  proto.getBoundingClientRect = () => ({ top, bottom: top + 80, left: 0, right: 100, width: 100, height: 80 });
  return shown;
}
const unwatchScroll = () => {
  const proto = dom.window.HTMLElement.prototype as any;
  delete proto.scrollIntoView;
  delete proto.getBoundingClientRect;
};

test("on a tablet the thread is under the graph too: a tapped line scrolls its node into view only when it's off screen", async () => {
  (width = 900), (md = true), (xl = false);
  work = { deliveries: [DELIVERY()], outside: [], idle: [] };
  const { unmount } = await render();
  try {
  await click(button("Live"));
  await click(button("#35 Login redirect"));
  let shown = watchScroll(-450);
  await click(all("button").find((b) => text(b).startsWith("✗QA"))!);
  assert.ok(shown.at(-1)?.hasAttribute("data-lit"), "the lit node, off screen above");
  shown = watchScroll(200);
  await click(all("button").find((b) => text(b).startsWith("✓Security"))!);
  assert.equal(shown.length, 0, "already in view: no jump");
  } finally {
    unwatchScroll();
    await unmount();
  }
});

test("a ticket that waits for you: warn in the list, its thread and the graph say it went to you; the CI's line names it once", async () => {
  (width = 1000), (md = true), (xl = true);
  const T49 = { ...T35, number: 49, title: "Too many rounds here", state: "needs_human", step: null, rounds: 2, log: [...T35.log, { at: ago(1), by: "qa", what: "changes", note: "Still loops." }] };
  work = { deliveries: [DELIVERY({ tickets: [T49, DELIVERY().tickets![2]], steps: [] })], outside: [], idle: [] };
  const { div, unmount } = await render();
  try {
  await click(button("Live"));
  const word = all("section[aria-label='Moving now'] li span").find((s) => text(s) === "Waits for you")!;
  assert.ok(word.className.includes("text-warn"), "warn, not accent");
  assert.equal(div.querySelector("section[aria-label='Moving now'] .bg-accent"), null, "no moving dot");
  assert.match(text(div.querySelector("section[aria-label='Moving now'] li")!), /Waits for you ?· Round 2 ?· /, "its last round, as its thread ends");
  await click(button("#49 Too many rounds here"));
  const rounds = [...div.querySelector('ol[aria-label="Rounds"]')!.children].map(text);
  assert.equal(rounds.at(-1), "!Too many rounds. Waits for you.");
  assert.ok(!rounds.at(-1)!.startsWith("Round"));
  assert.match(text(div), /Too many rounds\. Waits for you\.Tap a line/);
  assert.doesNotMatch(text(div), /Every check ran again/);
  await click(button("#38 Export CSV"));
  assert.deepEqual([...div.querySelector('ol[aria-label="Rounds"]')!.children].map(text).slice(-2), ["✓CIPassed6m", "✓Passed every check"]);
  } finally {
    await unmount();
  }
});

test("with no Delivery running, Live says so and links to the Issues board", async () => {
  (width = 1000), (md = true), (xl = true);
  work = { deliveries: [], outside: [], idle: [] };
  const { div, unmount } = await render();
  try {
  await click(button("Live"));
  assert.match(text(div), /No Delivery is running/);
  assert.equal(all("a").find((a) => text(a) === "Open Issues")!.getAttribute("href"), "/issues");
  } finally {
    await unmount();
  }
});
