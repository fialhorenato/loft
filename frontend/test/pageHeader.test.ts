// The one page header (#1024) in jsdom: its slots, and Needs you with no Close and an empty state that points at Live view.
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { JSDOM } from "jsdom";
import { createServer, type ViteDevServer } from "vite";
import { act, createElement as h, type ReactNode } from "react";

const dom = new JSDOM("<!doctype html><body></body>", { url: "http://localhost/", pretendToBeVisual: true });
Object.assign(globalThis, { window: dom.window, document: dom.window.document, IS_REACT_ACT_ENVIRONMENT: true });
for (const k of ["HTMLElement", "Node", "Event", "MouseEvent", "CustomEvent", "localStorage"]) Object.assign(globalThis, { [k]: (dom.window as any)[k] });
Object.assign(globalThis, { EventSource: class { onopen: (() => void) | null = null; constructor() { setTimeout(() => this.onopen?.(), 0); } addEventListener() {} removeEventListener() {} close() {} } });

const agent = (id: string, running: boolean) => ({ id, name: id, project: "loft", group: "loft", role: "dev", avatar: { svg: "<svg/>" }, status: running ? "running" : "idle", status_text: "", running, interval_minutes: 0 });
// When set, GET /api/deliveries/live answers 500.
let liveFails = false;
globalThis.fetch = (async (url: string) => {
  if (url.includes("/api/agents")) return new Response(JSON.stringify([agent("A", true), agent("B", true), agent("C", false)]));
  if (url.includes("/api/deliveries/live") && liveFails) return new Response(JSON.stringify({ error: "boom" }), { status: 500 });
  if (url.includes("/api/deliveries/live")) return new Response(JSON.stringify({ deliveries: [{ state: "running", steps: [] }, { state: "paused", steps: [] }], outside: [], idle: [] }));
  if (url.includes("/api/needs-you/seen")) return new Response("{}");
  if (url.includes("/api/needs-you")) return new Response(JSON.stringify({ version: 1, count: 0, urgent: 0, new: 0, new_urgent: 0, generated_at: "", items: [] }));
  return new Promise(() => {});
}) as typeof fetch;

let vite: ViteDevServer;
let mod: (path: string) => Promise<Record<string, any>>;
before(async () => {
  vite = await createServer({ logLevel: "silent", appType: "custom", server: { middlewareMode: true, hmr: false } });
  mod = (p) => vite.ssrLoadModule(p);
});
after(() => { vite.close(); dom.window.close(); });

async function render(node: ReactNode) {
  const { createRoot } = await import("react-dom/client");
  const { MemoryRouter } = await mod("/test/withRouter.ts");
  const div = document.body.appendChild(document.createElement("div"));
  const root = createRoot(div);
  await act(async () => root.render(h(MemoryRouter, null, node)));
  await act(() => new Promise((r) => setTimeout(r, 100)));
  return { div, done: () => (act(() => root.unmount()), div.remove()) };
}

test("the header holds a back link, the title with its counts, a subtitle and the actions", async () => {
  const { PageHeader, Count } = await mod("/src/components/PageHeader.tsx");
  const { div, done } = await render(h(PageHeader, {
    back: { to: "/settings", label: "Settings" },
    title: "Clean up",
    counts: h(Count, { tone: "warn" }, "48 workspaces"),
    subtitle: "What each agent keeps on disk.",
    actions: h("button", null, "Delete"),
  }));
  try {
    const header = div.querySelector("header")!;
    assert.equal(header.querySelector("a")!.getAttribute("href"), "/settings");
    assert.equal(header.querySelector("a")!.textContent!.trim(), "Settings");
    const title = header.querySelector("h1")!;
    assert.equal(title.firstChild!.textContent, "Clean up");
    assert.equal(title.querySelector("span")!.textContent, "48 workspaces");
    assert.match(title.querySelector("span")!.className, /font-mono/);
    assert.match(title.querySelector("span")!.className, /text-warn/);
    assert.equal(header.querySelector("p")!.textContent, "What each agent keeps on disk.");
    const actions = header.querySelector("button")!.parentElement!;
    // The text keeps 320px: when the actions don't fit beside it they wrap under it, left aligned (jsdom has no layout).
    assert.match(header.className, /(^| )flex-wrap( |$)/);
    assert.match(title.parentElement!.className, /flex-\[1_1_320px\]/);
    assert.match(title.parentElement!.className, /max-md:basis-full/, "below 768px the actions always go under the text");
    assert.doesNotMatch(actions.className, /justify-end/, "wrapped, they start at the text's left edge");
  } finally {
    done();
  }
});

test("with no back link and no actions, only the title and subtitle show", async () => {
  const { PageHeader } = await mod("/src/components/PageHeader.tsx");
  const { div, done } = await render(h(PageHeader, { title: "Settings", subtitle: "How Loft runs on this Mac." }));
  try {
    const header = div.querySelector("header")!;
    assert.equal(header.querySelector("a"), null);
    assert.equal(header.children.length, 1, "just the text");
    assert.equal(header.querySelector("h1")!.textContent, "Settings");
  } finally {
    done();
  }
});

test("Live view counts every team, Leads too, and 0 working isn't drawn in the accent", async () => {
  const { LiveCounts } = await mod("/src/pages/LiveView.tsx");
  const card = (state: string) => ({ state });
  const counts = async (...teams: object[]) => {
    const { div, done } = await render(h(LiveCounts, { teams }));
    const spans = [...div.querySelectorAll("span")].map((s) => [s.textContent, s.className.includes("text-accent")]);
    done();
    return spans;
  };
  assert.deepEqual(await counts({ hub: { lead: card("working") }, cards: [card("idle"), card("needs_you")] }), [["1 working", true], ["1 needs you", false]]);
  assert.deepEqual(await counts({ hub: { lead: card("needs_you") }, cards: [card("idle")] }), [["0 working", false], ["1 needs you", false]]);
  assert.deepEqual(await counts({ hub: { name: "loft" }, cards: [card("idle")] }), [["0 working", false]]);
  assert.deepEqual(await counts({ hub: { lead: card("working") }, cards: [] }, { hub: { name: "No team" }, cards: [card("working"), card("needs_you")] }), [["2 working", true], ["1 needs you", false]]);
});

test("Needs you has no Close, and its empty state says what runs and links to Live view", async () => {
  const { default: NeedsYouPage } = await mod("/src/pages/NeedsYou.tsx");
  const { div, done } = await render(h(NeedsYouPage));
  try {
    assert.equal(div.querySelector("h1")!.textContent, "Needs you");
    assert.ok(![...div.querySelectorAll("button")].some((b) => b.textContent!.trim() === "Close"), "no Close button");
    assert.ok(div.textContent!.includes("Nothing needs you."));
    assert.ok(div.textContent!.includes("2 agents working · 1 Delivery running"), "a paused Delivery isn't running");
    const link = [...div.querySelectorAll("a")].find((a) => a.textContent!.includes("See what they are doing"))!;
    assert.equal(link.getAttribute("href"), "/live");
  } finally {
    done();
  }
});

test("Needs you's empty state draws no line, and no skeleton for ever, when what's running can't be read", async () => {
  liveFails = true;
  const { default: NeedsYouPage } = await mod("/src/pages/NeedsYou.tsx");
  const { div, done } = await render(h(NeedsYouPage));
  try {
    assert.ok(div.textContent!.includes("Nothing needs you."));
    assert.ok(!div.textContent!.includes("working ·"), "no running line");
    assert.ok(!div.querySelector('[aria-label="Loading what\'s running"]'), "no skeleton");
  } finally {
    liveFails = false;
    done();
  }
});
