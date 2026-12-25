// Loft issue links in the web chat show a preview card (#801), in jsdom against a fake API.
import { after, before, beforeEach, test } from "node:test";
import assert from "node:assert/strict";
import { JSDOM } from "jsdom";
import { createServer, type ViteDevServer } from "vite";
import { act, createElement as h, type ReactNode } from "react";
import { issueIdFrom, issueIds } from "../src/lib/issueLinks.ts";

const dom = new JSDOM("<!doctype html><body></body>", { url: "http://localhost/", pretendToBeVisual: true });
Object.assign(globalThis, { window: dom.window, document: dom.window.document, IS_REACT_ACT_ENVIRONMENT: true });
for (const k of ["HTMLElement", "Node", "Event", "localStorage", "matchMedia", "getComputedStyle"]) Object.assign(globalThis, { [k]: (dom.window as any)[k] });
Object.assign(globalThis, { EventSource: class { addEventListener() {} removeEventListener() {} close() {} }, ResizeObserver: class { observe() {} unobserve() {} disconnect() {} } });

const task = (id: string, o: object) => ({
  id, title: id, description: "", labels: [], owner: "", state: "open", github: null, kind: "work", status: "todo", priority: "normal",
  project: "loft", agent_id: null, parent_id: null, depends_on: [], due_at: null, created_by: "user", note: "", summary: "", error: "",
  created_at: "", updated_at: "", started_at: null, completed_at: null, ...o,
});
const SPEC = task("spec-1", { title: "Loft issue links", labels: ["spec"], github: { repo: "octo/loft", number: 798, url: "", state: "open", updated_at: "", sub_total: 4 } });
const TICKET = task("tick-1", { title: "Issue cards on the web", labels: ["ticket"], parent_id: "spec-1", status: "in_progress" });
// A spec GitHub reports no sub-issues for yet (just published), whose planned Delivery has 3 tickets.
const FRESH = task("spec-2", { title: "Offline mode", labels: ["spec"], github: { repo: "octo/loft", number: 10, url: "", state: "open", updated_at: "", sub_total: 0 } });
const planned = (n: number) => ({ number: n, title: `t${n}`, state: "open", skipped: "" });
// A Loft-only spec: two open tickets and a cancelled one.
const LOCAL = task("spec-3", { title: "Local spec", labels: ["spec"] });
const KIDS = ["a", "b", "c"].map((k, i) => task(`kid-${k}`, { labels: ["ticket"], parent_id: "spec-3", status: i === 2 ? "cancelled" : "todo" }));
// A spec nobody planned in a project of two groups (#655), and one whose tickets wait on it.
const GROUPS = ["far ✨", "near"];
const PICK = task("spec-4", { title: "Pick a group", labels: ["spec"], project: "demo", github: { repo: "octo/demo", number: 20, url: "", state: "open", updated_at: "", sub_total: 1 } });
const AFTER = task("spec-5", { title: "After it", labels: ["spec"], project: "demo", github: { repo: "octo/demo", number: 30, url: "", state: "open", updated_at: "", sub_total: 1 } });
// Specs whose UI ticket waits for the design: one another Owner delivers (#1130), one that's yours.
const PEDRO = task("spec-6", { title: "Pedro's spec", labels: ["spec"], github: { repo: "octo/loft", number: 60, url: "", state: "open", updated_at: "", sub_total: 1 } });
const MINE = task("spec-7", { title: "My spec", labels: ["spec"], github: { repo: "octo/loft", number: 70, url: "", state: "open", updated_at: "", sub_total: 1 } });
const designWait = { tickets: ["octo/loft#61"], designer: { agent_id: "des", agent_name: "Designer" } };
const waitsOnPick = [{ blocker: "octo/demo#21", delivery: { repo: "octo/demo", spec: 20, project: "demo", started: false, issue_id: "spec-4", groups: GROUPS } }];

let calls: { method: string; url: string }[] = [];
let started = false;
globalThis.fetch = (async (url: string, init?: RequestInit) => {
  const method = init?.method ?? "GET";
  calls.push({ method, url });
  const body = url.endsWith("/api/issues") ? [SPEC, TICKET, FRESH, LOCAL, ...KIDS, PICK, AFTER, PEDRO, MINE]
    : url.endsWith("/spec-6/delivery") ? { state: "planned", started: false, owner: "pedro", owner_is_you: false, design_wait: designWait }
    : url.endsWith("/spec-7/delivery") ? { state: "planned", started: false, owner: "octo-me", owner_is_you: true, design_wait: designWait }
    : url.endsWith("/spec-4/delivery") ? { state: "planned", started: false, groups: GROUPS }
    : url.endsWith("/spec-5/delivery") ? { state: "planned", started: false, waits_on: waitsOnPick }
    : url.includes("/start-delivery?group=") ? { ok: true, duplicate: false, ticket: 21, state: "running", started: true }
    : url.endsWith("/spec-2/delivery") ? { state: "planned", started: false, tickets: [{ ...planned(11), state: "closed" }, planned(12), planned(13)] }
    : url.endsWith("/spec-1/start-delivery") ? ((started = true), { ok: true, duplicate: false, ticket: 801, state: "running", started: true })
    : url.endsWith("/spec-1/delivery") ? (started ? { state: "running", started: true } : null)
    : /\/api\/(agents|repos|deliveries\/summary)$|\/comments\?/.test(url) ? []
    : {};
  return new Response(JSON.stringify(body), { status: 200 });
}) as typeof fetch;
beforeEach(() => (calls = []));

let vite: ViteDevServer;
let MessageIssues: (p: object) => ReactNode;
let IssueModal: (p: object) => ReactNode;
let OpenIssue: any;
let MD_COMPONENTS: any;
let Markdown: any;
let MemoryRouter: (p: object) => ReactNode;
let Routes: (p: object) => ReactNode;
let Route: (p: object) => ReactNode;
let createRoot: typeof import("react-dom/client").createRoot;
before(async () => {
  ({ createRoot } = await import("react-dom/client"));
  vite = await createServer({ logLevel: "silent", appType: "custom", server: { middlewareMode: true, hmr: false } });
  ({ MessageIssues } = await vite.ssrLoadModule("/src/pages/agents/IssueCard.tsx"));
  ({ MD_COMPONENTS } = await vite.ssrLoadModule("/src/pages/agents/Chat.tsx"));
  ({ IssueModal } = await vite.ssrLoadModule("/src/pages/Tasks.tsx"));
  ({ OpenIssue } = await vite.ssrLoadModule("/src/lib/openIssue.ts"));
  ({ default: Markdown } = await vite.ssrLoadModule("react-markdown"));
  ({ MemoryRouter, Routes, Route } = await vite.ssrLoadModule("/test/withRouter.ts"));
});
after(() => vite.close());

const settle = () => act(() => new Promise((r) => setTimeout(r, 150)));

/** A chat message's text with its issue cards, on a router that names the page it lands on. */
async function message(text: string, open?: (id: string) => void) {
  const div = document.body.appendChild(document.createElement("div"));
  const root = createRoot(div);
  let page: ReactNode = h("div", null, h(Markdown, { components: MD_COMPONENTS }, text), h(MessageIssues, { text }));
  if (open) page = h(OpenIssue.Provider, { value: open }, page);
  act(() => root.render(h(MemoryRouter, { initialEntries: ["/agents/a"] }, h(Routes, null,
    h(Route, { path: "/agents/a", element: page }),
    h(Route, { path: "/issues/:id", element: h("p", { id: "landed" }, "issue page") }),
  ))));
  await settle();
  return { div, unmount: () => act(() => root.unmount()) };
}

test("a link is a Loft issue's when its path is /issues/<id>, relative or a full URL on this Loft's host", () => {
  const here = "my-mac.ts.net";
  assert.equal(issueIdFrom("/issues/spec-1", here), "spec-1");
  assert.equal(issueIdFrom("http://my-mac.ts.net:4000/issues/t1?x=1", here), "t1");
  assert.equal(issueIdFrom("http://MY-MAC.ts.net/issues/t1", here), "t1");
  assert.equal(issueIdFrom("http://127.0.0.1:7420/issues/t1", here), "t1", "a loopback link, which the chat points at this host");
  assert.equal(issueIdFrom("http://localhost/issues/t1", here), "t1");
  assert.equal(issueIdFrom("https://github.com/octo/loft/issues/42", here), undefined);
  for (const no of ["/issues/t1/comments", "/issues/", "loft://issues/t1", "issues/t1", "/agents/dev"]) assert.equal(issueIdFrom(no, here), undefined, no);
  assert.deepEqual(issueIds("[a](/issues/t2) see https://my-mac.ts.net/issues/t1 and [b](/issues/t2) /issues/t9 in plain text", here), ["t2", "t1"]);
  // The page's own host is the default.
  assert.equal(issueIdFrom("http://localhost:4000/issues/t1"), "t1");
});

test("a link inside code gets no card; one with a title does", () => {
  const text = [
    "Link it as `[title](/issues/t1)` in your reply.",
    "```md",
    "[x](/issues/t2)",
    "```",
    "~~~",
    "http://localhost/issues/t3",
    "~~~",
    "Real: [t4](/issues/t4 \"Offline mode\") and ``[t5](/issues/t5)``",
  ].join("\n");
  assert.deepEqual(issueIds(text, "h"), ["t4"]);
  // An unclosed fence runs to the end of the message, as Markdown renders it.
  assert.deepEqual(issueIds("[a](/issues/t1)\n```\n[b](/issues/t2)", "h"), ["t1"]);
});

test("a bare issue URL at the end of a sentence leaves its punctuation out", () => {
  assert.deepEqual(issueIds("Take a look at http://localhost:20091/issues/tk-1022.", "h"), ["tk-1022"]);
  assert.deepEqual(issueIds("See http://h/issues/t1, http://h/issues/t2?! and 'http://h/issues/t3'", "h"), ["t1", "t2", "t3"]);
});

test("a flood of `](` with no `)` parses quickly", () => {
  const start = performance.now();
  assert.deepEqual(issueIds("](".repeat(50_000) + " [a](/issues/t1)", "h"), ["t1"]);
  assert.ok(performance.now() - start < 500, `took ${performance.now() - start} ms`);
});

test("a bare URL with a long run of dots parses quickly", () => {
  const start = performance.now();
  assert.deepEqual(issueIds("http://h/" + ".".repeat(100_000) + "a [b](/issues/t1)", "h"), ["t1"]);
  assert.ok(performance.now() - start < 500, `took ${performance.now() - start} ms`);
});

test("a link's issue id is matched lowercase, as Loft stores its UUIDs", () => {
  assert.equal(issueIdFrom("/issues/ABC-123", "h"), "abc-123");
  assert.deepEqual(issueIds("[a](/issues/T1) [b](/issues/t1)", "h"), ["t1"]);
});

test("a link to /issues/<id> on another host is not a Loft issue's", () => {
  assert.equal(issueIdFrom("https://redmine.example.com/issues/t1", "my-mac.ts.net"), undefined);
  assert.equal(issueIdFrom("https://my-mac.ts.net.evil.com/issues/t1", "my-mac.ts.net"), undefined);
  assert.deepEqual(issueIds("see https://redmine.example.com/issues/t1 and [x](https://redmine.example.com/issues/t2)", "my-mac.ts.net"), []);
});

test("a link with a malformed escape is no Loft issue's, and its message still renders", async () => {
  for (const bad of ["/issues/%ff", "/issues/100%", "http://localhost/issues/100%"]) assert.equal(issueIdFrom(bad, "h"), undefined, bad);
  assert.deepEqual(issueIds("[x](/issues/100%) and http://localhost/issues/%ff", "h"), []);
  const { div, unmount } = await message("See [x](/issues/%ff) and plain http://localhost/issues/100% done");
  assert.ok(div.textContent!.includes("See x and plain"), div.innerHTML);
  unmount();
});

test("a spec waiting for its Delivery shows its fields and Start delivery, which starts it", async () => {
  started = false;
  const { div, unmount } = await message("Start [Loft issue links](/issues/spec-1) when you can.");
  const card = div.querySelector('[data-issue-card="spec-1"]')!;
  assert.ok(card, div.innerHTML);
  const text = card.textContent!;
  for (const s of ["Spec", "octo/loft#798", "Loft issue links", "loft", "0 of 4 tickets done", "Start delivery"]) assert.ok(text.includes(s), `${s} in ${text}`);
  const startBtn = [...card.querySelectorAll("button")].find((b) => b.textContent === "Start delivery")!;
  act(() => startBtn.click());
  await settle();
  assert.ok(calls.some((c) => c.method === "POST" && c.url.endsWith("/issues/spec-1/start-delivery")), JSON.stringify(calls));
  assert.ok(![...card.querySelectorAll("button")].some((b) => b.textContent === "Start delivery"), "gone once it started");
  unmount();
});

const button = (el: Element, text: string) => [...el.querySelectorAll("button")].find((b) => b.textContent === text) as HTMLButtonElement | undefined;
const posts = () => calls.filter((c) => c.method === "POST").map((c) => c.url);

test("in a project of two groups, the card's Start delivery asks which group delivers the spec before it starts", async () => {
  const { div, unmount } = await message("Start [it](/issues/spec-4).");
  const card = div.querySelector('[data-issue-card="spec-4"]')!;
  act(() => button(card, "Start delivery")!.click());
  await settle();
  assert.deepEqual(posts(), [], "nothing starts before the pick");
  const choice = card.querySelector("[data-group-choice]")!;
  assert.ok(choice.textContent!.includes("Agents of 2 groups work in demo. Which one delivers this spec?"), choice.textContent!);
  assert.equal(document.activeElement, choice.querySelector('[data-group="far ✨"]'), "focus on the first group");
  assert.ok(!button(card, "Start delivery"), "the choice stands for Start");
  // Cancel brings Start back, focused.
  act(() => button(choice, "Cancel")!.click());
  await settle();
  assert.equal(card.querySelector("[data-group-choice]"), null);
  assert.equal(document.activeElement, button(card, "Start delivery"));
  act(() => button(card, "Start delivery")!.click());
  await settle();
  act(() => (card.querySelector('[data-group="far ✨"]') as HTMLButtonElement).click());
  await settle();
  assert.deepEqual(posts(), ["/api/issues/spec-4/start-delivery?group=far%20%E2%9C%A8"]);
  assert.equal(card.querySelector("[data-group-choice]"), null);
  assert.ok(!button(card, "Start delivery"), "gone once it started");
  unmount();
});

test("a spec another Owner delivers shows no design wait nor UI grill on its card; one of yours does", async () => {
  const { div, unmount } = await message("See [Pedro's](/issues/spec-6) and [mine](/issues/spec-7).");
  try {
    const pedro = div.querySelector('[data-issue-card="spec-6"]')!;
    assert.ok(pedro.textContent!.includes("Delivered by @pedro"), pedro.textContent!);
    assert.ok(!pedro.querySelector("[data-design-wait]"), pedro.textContent!);
    assert.ok(!button(pedro, "UI grill") && !button(pedro, "Start delivery"));
    const mine = div.querySelector('[data-issue-card="spec-7"]')!;
    assert.ok(mine.querySelector("[data-design-wait]"), mine.textContent!);
    assert.ok(button(mine, "UI grill"));
  } finally {
    unmount();
  }
});

test("Start … first on the waits-on warning asks the other spec's group when its Start does", async () => {
  const { div, unmount } = await message("Start [it](/issues/spec-5).");
  const card = div.querySelector('[data-issue-card="spec-5"]')!;
  act(() => button(card, "Start delivery")!.click());
  await settle();
  act(() => button(card, "Start octo/demo#20 first")!.click());
  await settle();
  assert.deepEqual(posts(), []);
  const choice = card.querySelector("[data-group-choice]")!;
  assert.ok(choice.textContent!.includes("work in demo"), choice.textContent!);
  act(() => button(choice, "Cancel")!.click());
  await settle();
  assert.equal(document.activeElement, button(card, "Start octo/demo#20 first"), "focus back on its button");
  act(() => button(card, "Start octo/demo#20 first")!.click());
  await settle();
  act(() => (card.querySelector('[data-group="near"]') as HTMLButtonElement).click());
  await settle();
  assert.deepEqual(posts(), ["/api/issues/spec-4/start-delivery?group=near"]);
  unmount();
});

test("a spec's card counts its tickets as the issue page does: the Delivery's, else GitHub's, else its open Loft children", async () => {
  const { div, unmount } = await message("See [a](/issues/spec-2) and [b](/issues/spec-3).");
  const text = (id: string) => div.querySelector(`[data-issue-card="${id}"]`)?.textContent ?? "";
  assert.ok(text("spec-2").includes("loft · 1 of 3 tickets done"), text("spec-2"));
  assert.ok(text("spec-3").includes("0 of 2 tickets done"), text("spec-3"));
  unmount();
});

test("a ticket's card names its parent and no Start delivery; tapping it opens the issue", async () => {
  const { div, unmount } = await message("Done: [Issue cards on the web](/issues/tick-1)");
  const card = div.querySelector('[data-issue-card="tick-1"]')!;
  const text = card.textContent!;
  for (const s of ["Ticket", "Issue cards on the web", "Part of Loft issue links"]) assert.ok(text.includes(s), `${s} in ${text}`);
  assert.equal(card.querySelector("button"), null);
  act(() => (card.querySelector('a[href="/issues/tick-1"]') as HTMLElement).click());
  assert.ok(div.querySelector("#landed"), "on the issue page");
  unmount();
});

test("a link to an issue Loft doesn't list stays a plain link, with no card", async () => {
  const { div, unmount } = await message("See [the old one](/issues/gone-9).");
  assert.equal(div.querySelector("[data-issue-card]"), null);
  const a = div.querySelector("a")!;
  assert.equal(a.textContent, "the old one");
  assert.equal(a.getAttribute("href"), "/issues/gone-9");
  unmount();
});

const click = (el: Element, o: MouseEventInit = {}) => act(() => { el.dispatchEvent(new dom.window.MouseEvent("click", { bubbles: true, cancelable: true, button: 0, ...o })); });

test("in the chat, a link or card opens the issue in the modal; Cmd/Ctrl-click leaves it to the browser", async () => {
  const opened: string[] = [];
  const { div, unmount } = await message("See [the ticket](/issues/tick-1).", (id) => opened.push(id));
  const [link, card] = [...div.querySelectorAll('a[href="/issues/tick-1"]')];
  click(link);
  click(card);
  assert.deepEqual(opened, ["tick-1", "tick-1"]);
  assert.ok(!div.querySelector("#landed"), "the chat stays");
  for (const mod of [{ metaKey: true }, { ctrlKey: true }]) {
    const e = new dom.window.MouseEvent("click", { bubbles: true, cancelable: true, button: 0, ...mod });
    link.addEventListener("click", (ev) => ev.preventDefault(), { once: true }); // jsdom can't open a tab
    act(() => { link.dispatchEvent(e); });
  }
  assert.deepEqual(opened, ["tick-1", "tick-1"], "a modified click doesn't open the modal");
  unmount();
});

test("the issue modal links to the Issues page, keeps links between issues in it, and closes on ✕", async () => {
  const div = document.body.appendChild(document.createElement("div"));
  const root = createRoot(div);
  let closed = 0;
  act(() => root.render(h(MemoryRouter, { initialEntries: ["/agents/a"] }, h(Routes, null,
    h(Route, { path: "/agents/a", element: h(IssueModal, { id: "tick-1", onClose: () => closed++ }) }),
    h(Route, { path: "/issues/:id", element: h("p", { id: "landed" }, "issue page") }),
  ))));
  await settle();
  const dialog = () => document.querySelector('[role="dialog"]')!;
  assert.match(dialog().querySelector("h1")!.textContent!, /Issue cards on the web/);
  assert.ok(dialog().querySelector('a[href="/issues/tick-1"][title="Open this issue on the Issues page"]'), "Open in Issues");
  // Its spec, linked from the header, opens in the same modal.
  click(dialog().querySelector('a[href="/issues/spec-1"]')!);
  await settle();
  assert.match(dialog().querySelector("h1")!.textContent!, /Loft issue links/);
  assert.ok(!document.querySelector("#landed"), "still over the chat");
  click(dialog().querySelector('button[aria-label="Close"]')!);
  assert.equal(closed, 1);
  act(() => root.unmount());
});
