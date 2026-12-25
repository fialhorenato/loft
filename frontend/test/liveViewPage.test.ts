// The Live view in jsdom (#982, #983, #1026, #1120, #1121): every team on one board with a card in each state, kept live, its zoom, and how it opens from Agents.
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { JSDOM } from "jsdom";
import { createServer, type ViteDevServer } from "vite";
import { act, createElement as h, type ReactNode } from "react";

const dom = new JSDOM("<!doctype html><body></body>", { url: "http://localhost/", pretendToBeVisual: true });
Object.assign(globalThis, { window: dom.window, document: dom.window.document, IS_REACT_ACT_ENVIRONMENT: true });
for (const k of ["HTMLElement", "Node", "Event", "MouseEvent", "CustomEvent", "localStorage", "sessionStorage", "getComputedStyle", "requestAnimationFrame", "cancelAnimationFrame"]) Object.assign(globalThis, { [k]: (dom.window as any)[k] });
// The media queries that match: none by default, so a desktop with motion.
const media = new Set<string>();
const matchMedia = (query: string) => ({ matches: media.has(query), media: query, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {} });
Object.assign(dom.window, { matchMedia });
Object.assign(globalThis, { matchMedia, EventSource: class { onopen: (() => void) | null = null; constructor() { setTimeout(() => this.onopen?.(), 0); } addEventListener() {} removeEventListener() {} close() {} }, ResizeObserver: class {
  cb: () => void;
  constructor(cb: () => void) { this.cb = cb; }
  observe(el: Element) { observed.push([el, this.cb]); }
  unobserve() {}
  disconnect() { observed = observed.filter(([, cb]) => cb !== this.cb); }
} });
// What each ResizeObserver watches.
let observed: [Element, () => void][] = [];

const at = new Date(Date.now() - 12 * 60_000).toISOString();
const asked = new Date(Date.now() - 5 * 60_000).toISOString();
const agent = (id: string, over: object = {}) => ({ id, name: id, project: "loft", group: "loft", role: "dev", avatar: { svg: "<svg/>" }, status: "idle", status_text: "", last_run_at: at, interval_minutes: 0, total_cost_usd: 0, quiet_hours: [], ...over });
const AGENTS = [
  agent("Lead", { role: "lead", status_text: "Planning" }),
  agent("Idler", { status_text: "Done for now" }),
  agent("Asker", { status: "waiting", status_text: "Needs Bash permission" }),
  agent("Builder", { running: true, status: "running", status_text: "Building #982" }),
  agent("Waiter", { running: true, status: "running", waiting_on: ["CI"], status_text: "Waiting on CI" }),
  agent("Failer", { status: "error", status_text: "Last run failed" }),
  agent("Submitter", { status_text: "Submitted #979" }),
  agent("Outsider", { group: "acme" }),
];
const stepAt = new Date(Date.now() - 3 * 60_000).toISOString();
const ciAt = new Date(Date.now() - 8 * 60_000).toISOString();
// Live work: Builder's run is on #977's Build step; Submitter waits on #979's CI. Only the first test sends it.
const LIVE_WORK = {
  deliveries: [{ steps: [{ agent_id: "Builder", agent_name: "Builder", ticket: 977, title: "Quiet fold", what: null, step: "Build", since: stepAt }], waiting: [{ agent_id: "Submitter", agent_name: "Submitter", ticket: 979, title: "Export agent", on: "ci", step: "QA + Security + Designer + Code Review", since: ciAt }] }],
  outside: [],
  idle: [],
};
let liveWork: object | null = null;
const nyItem = (id: string) => ({ id, type: "permission", urgency: 3, agent: { id: "Asker", name: "Asker" }, task_id: null, title: `Asker asks (${id})`, reason: "", text: "", created_at: asked, age_seconds: 0, links: [], actions: [], project: null, seen: true });
let showLiveView = false;
let showSimulator = false;
let settingsFail = false;
let settingsReads = 0;
// GET /api/system: null is a Mac with no reading yet. `systemReads` counts the readings the page has read.
let system: object | null = null;
let systemReads = 0;
globalThis.fetch = (async (url: string) => {
  if (url.includes("/api/agents")) return new Response(JSON.stringify(AGENTS));
  if (url.includes("/api/permissions")) return new Response(JSON.stringify([{ id: "p1", agent_id: "Asker", source: "prompt", tool_name: "Bash", input: {}, reason: "", rule: "", status: "pending", created_at: asked }]));
  if (url.includes("/api/settings") && settingsFail) throw new Error("offline");
  if (url.includes("/api/settings") && ++settingsReads) return new Response(JSON.stringify({ settings: { show_live_view: showLiveView, show_simulator: showSimulator } }));
  if (url.includes("/api/system") && system) return { ok: true, json: async () => (systemReads++, system) } as unknown as Response;
  if (url.includes("/api/info")) return new Response(JSON.stringify({ platform: "macos", features: ["simulator"] }));
  if (url.includes("/api/deliveries/live") && liveWork) return new Response(JSON.stringify(liveWork));
  if (url.includes("/api/needs-you/seen")) return new Response("{}");
  if (url.includes("/api/needs-you")) return new Response(JSON.stringify({ version: 1, count: 2, urgent: 2, new: 0, new_urgent: 0, generated_at: asked, items: [nyItem("permission:p0"), nyItem("permission:p1")] }));
  return new Promise(() => {});
}) as typeof fetch;

let vite: ViteDevServer;
let mod: (path: string) => Promise<Record<string, any>>;
before(async () => {
  vite = await createServer({ logLevel: "silent", appType: "custom", server: { middlewareMode: true, hmr: false } });
  mod = (p) => vite.ssrLoadModule(p);
});
after(() => { vite.close(); dom.window.close(); });

const settle = () => act(() => new Promise((r) => setTimeout(r, 100)));
async function render(node: (MemoryRouter: any) => ReactNode) {
  const { createRoot } = await import("react-dom/client");
  const { MemoryRouter } = await mod("/test/withRouter.ts");
  const div = document.body.appendChild(document.createElement("div"));
  const root = createRoot(div);
  act(() => root.render(node(MemoryRouter)));
  await settle();
  return { div, done: () => { act(() => root.unmount()); div.remove(); } };
}

// jsdom has no layout: the canvas is 1440×800 and everything else is 0×0.
const proto = dom.window.Element.prototype;
const realRect = proto.getBoundingClientRect;
const rect = (left: number, top: number, width: number, height: number) => ({ left, top, width, height, right: left + width, bottom: top + height, x: left, y: top, toJSON() {} }) as DOMRect;
proto.getBoundingClientRect = function (this: Element) {
  return this.hasAttribute("data-board-canvas") ? rect(0, 100, 1440, 800) : realRect.call(this);
};
const scaleOf = (div: Element) => Number((div.querySelector("[data-board]") as HTMLElement).style.transform.match(/scale\(([\d.]+)\)/)![1]);
const zoomText = (div: Element) => div.querySelector('[aria-label="Zoom to 100%"]')!.textContent;

test("every team is a frame on one board, biggest first, with no selector: the Lead's sticker, cards in state order, lines and a No team frame", async () => {
  localStorage.clear();
  sessionStorage.clear();
  liveWork = LIVE_WORK;
  const { agentsList } = await mod("/src/hooks/lists.ts");
  const { default: LiveViewPage } = await mod("/src/pages/LiveView.tsx");
  const { div, done } = await render((R) => h(R, null, h(LiveViewPage)));
  act(() => agentsList.set(() => [...AGENTS, agent("Loner", { group: "" })]));
  await settle();
  try {
    assert.equal(div.querySelector('button[aria-label^="Team:"]'), null, "no team selector");
    const frames = [...div.querySelectorAll("section[data-frame]")];
    assert.deepEqual(frames.map((f) => f.getAttribute("aria-label")), ["loft", "acme", "No team"]);
    assert.match(div.querySelector("h1")!.textContent!, /1 working.*1 needs you/, "the header counts every team");
    assert.match(div.textContent!, /Every team at a glance: who is working, who is waiting and who needs you\. Open a card for that agent's chat\./);

    // The Lead: its sticker alone, a link to its chat, its state in the tooltip and the accessible name.
    const lead = frames[0].querySelector("a[data-hub]")!;
    assert.equal(lead.getAttribute("href"), "/agents/Lead");
    assert.equal(lead.getAttribute("title"), "Lead, Idle: Planning");
    assert.equal(lead.getAttribute("aria-label"), "Lead, Lead, Idle: Planning");
    assert.match(lead.className, /opacity-50/, "an Idle Lead is dimmed, with no mark");
    assert.equal(lead.querySelectorAll("span[aria-hidden]").length, 0);

    const cards = [...frames[0].querySelectorAll("li a")];
    assert.deepEqual(cards.map((c) => c.getAttribute("data-state")), ["needs_you", "error", "working", "waiting", "waiting", "idle"]);
    assert.deepEqual(cards.map((c) => c.getAttribute("href")), ["/needs-you?item=permission%3Ap1", "/agents/Failer", "/agents/Builder", "/agents/Submitter", "/agents/Waiter", "/agents/Idler"]);
    assert.match(cards[2].textContent!, /Working.*3m.*#977 Quiet fold · Build/);
    assert.ok(cards.every((c) => c.className.includes("h-[60px]")), "cards are 60px high");
    // Lines from the sticker's right edge, at its middle, to each Working, Needs you or Error card's left edge.
    const lines = [...frames[0].querySelectorAll("svg path")].map((p) => [p.getAttribute("data-tone"), p.getAttribute("d")]);
    assert.deepEqual(lines, [["warn", "M72 36 C94 36 90 30 112 30"], ["bad", "M72 36 C94 36 90 98 112 98"], ["line", "M72 36 C94 36 90 166 112 166"]]);
    assert.equal(frames[0].querySelector("svg")!.getAttribute("aria-hidden"), "true");

    assert.equal(frames[1].querySelector("[data-hub]"), null, "a team with no Lead has no hub");
    assert.equal(frames[1].querySelector("svg"), null, "and no lines");
    assert.deepEqual([...frames[2].querySelectorAll("li a")].map((a) => a.getAttribute("href")), ["/agents/Loner"]);

    // Live: an agent starting a run moves up without a reload.
    act(() => agentsList.set((as: any[]) => as.map((a) => (a.id === "Idler" ? { ...a, running: true, status: "running", status_text: "Picked up #983" } : a))));
    await settle();
    assert.deepEqual([...div.querySelectorAll('section[aria-label="loft"] li a')].map((c) => c.getAttribute("data-state")), ["needs_you", "error", "working", "working", "waiting", "waiting"]);
  } finally {
    done();
    liveWork = null;
    agentsList.set(() => AGENTS);
  }
});

test("the board opens at Fit; − + % Fit and the keys zoom; the view is kept for the session and restored", async () => {
  sessionStorage.clear();
  const { default: LiveViewPage } = await mod("/src/pages/LiveView.tsx");
  let r = await render((R) => h(R, null, h(LiveViewPage)));
  try {
    const fit = scaleOf(r.div);
    assert.ok(fit > 0 && fit <= 1, "at Fit, never above 100%");
    assert.equal(zoomText(r.div), `${Math.round(fit * 100)}%`);
    assert.equal(r.div.querySelector('[role="group"][aria-label="Zoom"]')!.querySelectorAll("button").length, 4);
    // The canvas is a tab stop with a ring for the keyboard only.
    assert.match(r.div.querySelector("[data-board-canvas]")!.className, /focus-visible:outline-accent/);
    act(() => (r.div.querySelector('[aria-label="Zoom in"]') as HTMLElement).click());
    assert.ok(Math.abs(scaleOf(r.div) - fit * 1.25) < 1e-6);
    act(() => (r.div.querySelector('[aria-label="Zoom out"]') as HTMLElement).click());
    act(() => (r.div.querySelector('[aria-label="Zoom out"]') as HTMLElement).click());
    assert.ok(scaleOf(r.div) >= Math.min(fit, 0.25) - 1e-9, "never below the lowest zoom");
    act(() => (r.div.querySelector('[aria-label="Zoom to 100%"]') as HTMLElement).click());
    assert.equal(scaleOf(r.div), 1);
    act(() => void window.dispatchEvent(new dom.window.KeyboardEvent("keydown", { key: "+" })));
    assert.equal(scaleOf(r.div), 1.25);
    assert.equal(r.div.querySelector('[aria-label="Zoom in"]')!.getAttribute("aria-disabled"), null);
    for (let i = 0; i < 6; i++) act(() => void window.dispatchEvent(new dom.window.KeyboardEvent("keydown", { key: "=" })));
    assert.equal(scaleOf(r.div), 2, "never above 200%");
    assert.equal(r.div.querySelector('[aria-label="Zoom in"]')!.getAttribute("aria-disabled"), "true", "+ looks off at 200%, still focusable");
    assert.equal((r.div.querySelector('[aria-label="Zoom in"]') as HTMLButtonElement).disabled, false);
    act(() => void window.dispatchEvent(new dom.window.KeyboardEvent("keydown", { key: "0" })));
    assert.equal(scaleOf(r.div), 1);
    // A key typed in a field is typing, not zoom.
    const input = r.div.appendChild(document.createElement("input"));
    act(() => void input.dispatchEvent(new dom.window.KeyboardEvent("keydown", { key: "-", bubbles: true })));
    assert.equal(scaleOf(r.div), 1);
    input.remove();
    // Ctrl-scroll zooms; a plain scroll pans.
    const canvas = r.div.querySelector("[data-board-canvas]")!;
    const board = r.div.querySelector("[data-board]") as HTMLElement;
    const before = board.style.transform;
    act(() => void canvas.dispatchEvent(new dom.window.WheelEvent("wheel", { deltaY: 40, deltaX: 0, cancelable: true })));
    assert.notEqual(board.style.transform, before);
    assert.equal(scaleOf(r.div), 1);
    act(() => void canvas.dispatchEvent(new dom.window.WheelEvent("wheel", { deltaY: -20, ctrlKey: true, cancelable: true })));
    assert.ok(scaleOf(r.div) > 1);
    const kept = board.style.transform;
    assert.match(sessionStorage.getItem("loft:live-board-view")!, /"fit":false/);
    r.done();

    // Back from a chat: the same view.
    r = await render((R) => h(R, null, h(LiveViewPage)));
    assert.equal((r.div.querySelector("[data-board]") as HTMLElement).style.transform, kept);
    // and Fit (or the 1 key) goes back to every team in view.
    act(() => void window.dispatchEvent(new dom.window.KeyboardEvent("keydown", { key: "1" })));
    await act(() => new Promise((r) => setTimeout(r, 400))); // it glides for 240 ms
    assert.equal(scaleOf(r.div), fit);
  } finally {
    r.done();
  }
});

test("a card that takes focus is brought into view, even after the browser scrolled the canvas to it", async () => {
  sessionStorage.clear();
  const { default: LiveViewPage } = await mod("/src/pages/LiveView.tsx");
  const { div, done } = await render((R) => h(R, null, h(LiveViewPage)));
  const real = proto.getBoundingClientRect;
  try {
    const canvas = div.querySelector("[data-board-canvas]") as HTMLElement;
    const board = div.querySelector("[data-board]") as HTMLElement;
    const y = () => Number(board.style.transform.match(/translate\([^,]+, ([-\d.]+)px\)/)![1]);
    const before = y();
    // The browser scrolled the canvas 100px down to the card, which now shows at 820–880 in a canvas ending at 900:
    // unscrolled it sits at 920–980, so the board moves up 96px (to 16px above the canvas's bottom).
    const card = div.querySelector('section[aria-label="loft"] li a') as HTMLElement;
    proto.getBoundingClientRect = function (this: Element) {
      return this === card ? rect(500, 820, 448, 60) : real.call(this);
    };
    canvas.scrollTop = 100;
    act(() => card.focus());
    assert.equal(y(), before - 96);
    assert.equal(canvas.scrollTop, 0, "the canvas itself never stays scrolled");
  } finally {
    proto.getBoundingClientRect = real;
    done();
  }
});

const key = (k: string, n = 1) => { for (let i = 0; i < n; i++) act(() => void window.dispatchEvent(new dom.window.KeyboardEvent("keydown", { key: k }))); };
const glided = () => act(() => new Promise((r) => setTimeout(r, 400))); // zoom to a team glides for 240 ms
const caption = (div: Element) => div.querySelector('section[aria-label="loft"] button[data-caption]') as HTMLElement;

// #1121: the caption never scales, and clicks it to zoom to its team.
test("a caption keeps its size at 25%, 60% and 200%, drops its count words when narrow, and zooms to its team on click", async () => {
  sessionStorage.clear();
  const { default: LiveViewPage } = await mod("/src/pages/LiveView.tsx");
  const { div, done } = await render((R) => h(R, null, h(LiveViewPage)));
  try {
    assert.equal(scaleOf(div), 1, "this board fits at 100%");
    assert.equal(caption(div).getAttribute("aria-label"), "Zoom to loft: 1 working, 1 needs you, 1 error");
    assert.equal(caption(div).textContent, "loft1 working1 needs you1 error");
    for (const [k, n] of [["=", 4], ["0", 1], ["-", 3], ["-", 3]] as const) {
      key(k, n);
      const z = scaleOf(div);
      const s = caption(div).style;
      assert.equal(s.transform, `scale(${1 / z})`, `unscaled at ${z}`);
      assert.equal(s.width, `${600 * z}px`, "as wide as the frame on screen");
      assert.equal(caption(div).textContent, 600 * z < 250 ? "loft111" : "loft1 working1 needs you1 error", `at ${z}`);
    }
    assert.ok(scaleOf(div) < 0.3);
    assert.equal(caption(div).style.height, `${84 * scaleOf(div)}px`, "below a third it keeps to the gap above the frame");
    act(() => caption(div).click());
    await glided();
    assert.equal(scaleOf(div), 1, "the whole team, at 100% at most");
  } finally {
    done();
  }
});

test("under 60% cards are far: sticker, name and state mark, the whole line as their name; a click zooms to the team, near it opens", async () => {
  sessionStorage.clear();
  const { MemoryRouter, Routes, Route } = await mod("/test/withRouter.ts");
  const { default: LiveViewPage } = await mod("/src/pages/LiveView.tsx");
  const { div, done } = await render(() => h(MemoryRouter, { initialEntries: ["/live"] }, h(Routes, null, h(Route, { path: "/live", element: h(LiveViewPage) }), h(Route, { path: "*", element: h("p", { id: "away" }) }))));
  try {
    key("-", 2);
    assert.ok(Math.abs(scaleOf(div) - 0.64) < 1e-9);
    const loft = () => div.querySelector('section[aria-label="loft"]')!;
    assert.equal(loft().querySelectorAll("[data-far-card]").length, 0, "at 64% the cards are near");
    assert.equal(loft().getAttribute("data-far"), null);
    key("-");
    assert.equal(loft().getAttribute("data-far"), "true");
    assert.match(loft().className, /cursor-zoom-in/);
    const cards = [...loft().querySelectorAll("li a")];
    assert.ok(cards.every((c) => c.hasAttribute("data-far-card") && c.className.includes("h-[60px]")), "every card is a far card, 60px high");
    assert.deepEqual(cards.map((c) => c.getAttribute("aria-label")), [
      "Asker, Needs you: Needs Bash permission", "Failer, Error: Last run failed", "Builder, Working: Building #982", "Waiter, Waiting: Waiting on CI", "Idler, Idle: Done for now", "Submitter, Idle: Submitted #979",
    ]);
    assert.equal(cards[0].getAttribute("title"), cards[0].getAttribute("aria-label"));
    assert.match(cards[0].className, /bg-warn/);
    assert.match(cards[1].className, /bg-bad/);
    assert.match(cards[2].className, /border-accent\/60/);
    assert.match(cards[3].className, /text-fg-2/);
    assert.match(cards[4].className, /opacity-50/);
    assert.deepEqual(cards.map((c) => c.querySelectorAll("[aria-hidden]:not(img)").length > 0), [true, true, true, true, false, false], "a state mark for all but Idle");
    assert.doesNotMatch(cards[2].textContent!, /Working|#982/, "no chip, time or second line");
    assert.deepEqual([...loft().querySelectorAll("svg path[data-tone]")].map((p) => p.getAttribute("stroke-width")), ["3", "3", "3"], "hub lines are 3px");

    act(() => (cards[2] as HTMLElement).click());
    assert.equal(div.querySelector("#away"), null, "far, a click doesn't open the chat");
    await glided();
    assert.equal(scaleOf(div), 1, "it zooms to the team");
    assert.equal(loft().getAttribute("data-far"), null);
    act(() => (loft().querySelectorAll("li a")[2] as HTMLElement).click());
    assert.ok(div.querySelector("#away"), "near, it opens");
  } finally {
    done();
  }
});

test("tabbing to a card while far zooms its team first, then brings the card into view", async () => {
  sessionStorage.clear();
  const { default: LiveViewPage } = await mod("/src/pages/LiveView.tsx");
  const { div, done } = await render((R) => h(R, null, h(LiveViewPage)));
  try {
    key("-", 3);
    assert.ok(scaleOf(div) < 0.6);
    const card = div.querySelector('section[aria-label="acme"] li a') as HTMLElement;
    act(() => card.focus());
    await glided();
    assert.equal(scaleOf(div), 1, "the team zoomed in");
    assert.equal(div.querySelector('section[aria-label="acme"]')!.getAttribute("data-far"), null);
    assert.equal(div.querySelector('section[aria-label="acme"] li a'), card, "the far card became the near one, the same link");
    assert.equal(document.activeElement, card, "and it keeps focus");
  } finally {
    done();
  }
});

test("a focused near card keeps focus when − takes the board under 60%", async () => {
  sessionStorage.clear();
  const { default: LiveViewPage } = await mod("/src/pages/LiveView.tsx");
  const { div, done } = await render((R) => h(R, null, h(LiveViewPage)));
  try {
    const card = div.querySelector('section[aria-label="acme"] li a') as HTMLElement;
    act(() => card.focus());
    key("-", 3);
    assert.ok(card.hasAttribute("data-far-card"), "far now");
    assert.equal(document.activeElement, card);
  } finally {
    done();
  }
});

test("a press on a far card doesn't zoom or move the board: the focus it gives is not the keyboard's", async () => {
  sessionStorage.clear();
  const { default: LiveViewPage } = await mod("/src/pages/LiveView.tsx");
  const { div, done } = await render((R) => h(R, null, h(LiveViewPage)));
  try {
    key("-", 3);
    const board = div.querySelector("[data-board]") as HTMLElement;
    const before = board.style.transform;
    const card = div.querySelector('section[aria-label="acme"] li a') as HTMLElement;
    act(() => void card.dispatchEvent(new dom.window.MouseEvent("pointerdown", { bubbles: true, button: 0 })));
    act(() => card.focus());
    await glided();
    assert.equal(board.style.transform, before, "the board stays as it was while the button is down");
    act(() => void window.dispatchEvent(new dom.window.MouseEvent("pointerup", { button: 0 })));
    act(() => card.blur());
    act(() => card.focus());
    await glided();
    assert.equal(scaleOf(div), 1, "after the release, keyboard focus zooms the team again");
  } finally {
    done();
  }
});

// A pointer event (jsdom has no PointerEvent): a MouseEvent with its pointerId.
const ptr = (target: EventTarget, type: string, x: number, y: number, id = 1) => {
  const e = new dom.window.MouseEvent(type, { bubbles: true, button: 0, clientX: x, clientY: y });
  Object.defineProperty(e, "pointerId", { value: id });
  act(() => void target.dispatchEvent(e));
};
const xy = (div: Element) => (div.querySelector("[data-board]") as HTMLElement).style.transform.match(/translate\(([-\d.]+)px, ([-\d.]+)px\)/)!.slice(1).map(Number);

test("a drag pans the board and doesn't open the card it started on; a press that moved under 5px opens it", async () => {
  sessionStorage.clear();
  const { MemoryRouter, Routes, Route } = await mod("/test/withRouter.ts");
  const { default: LiveViewPage } = await mod("/src/pages/LiveView.tsx");
  const { div, done } = await render(() => h(MemoryRouter, { initialEntries: ["/live"] }, h(Routes, null, h(Route, { path: "/live", element: h(LiveViewPage) }), h(Route, { path: "*", element: h("p", { id: "away" }) }))));
  try {
    const card = () => div.querySelector('section[aria-label="loft"] li a') as HTMLElement;
    const [x, y] = xy(div);
    ptr(card(), "pointerdown", 100, 100);
    ptr(window, "pointermove", 140, 130);
    ptr(window, "pointerup", 140, 130);
    assert.deepEqual(xy(div), [x + 40, y + 30], "the board follows the drag");
    act(() => card().click());
    assert.equal(div.querySelector("#away"), null, "the drag's click doesn't open the card");

    ptr(card(), "pointerdown", 100, 100);
    ptr(window, "pointermove", 103, 102);
    ptr(window, "pointerup", 103, 102);
    assert.deepEqual(xy(div), [x + 40, y + 30], "under 5px the board stays");
    act(() => card().click());
    assert.ok(div.querySelector("#away"), "and the press opens the card");
  } finally {
    done();
  }
});

test("two pointers pinch: the zoom follows their distance", async () => {
  sessionStorage.clear();
  const { default: LiveViewPage } = await mod("/src/pages/LiveView.tsx");
  const { div, done } = await render((R) => h(R, null, h(LiveViewPage)));
  try {
    assert.equal(scaleOf(div), 1);
    const canvas = div.querySelector("[data-board-canvas]")!;
    ptr(canvas, "pointerdown", 600, 400, 1);
    ptr(canvas, "pointerdown", 700, 400, 2);
    ptr(window, "pointermove", 750, 400, 2);
    assert.ok(Math.abs(scaleOf(div) - 1.5) < 1e-9, "100px apart to 150px: ×1.5");
    ptr(window, "pointerup", 750, 400, 2);
    ptr(window, "pointerup", 600, 400, 1);
  } finally {
    done();
  }
});

test("the arrows pan only while the canvas has focus; no key zooms while a dialog is open", async () => {
  sessionStorage.clear();
  const { default: LiveViewPage } = await mod("/src/pages/LiveView.tsx");
  const { div, done } = await render((R) => h(R, null, h(LiveViewPage)));
  try {
    const canvas = div.querySelector("[data-board-canvas]") as HTMLElement;
    const [x, y] = xy(div);
    key("ArrowLeft");
    assert.deepEqual(xy(div), [x, y], "not from elsewhere on the page");
    act(() => canvas.focus());
    act(() => void canvas.dispatchEvent(new dom.window.KeyboardEvent("keydown", { key: "ArrowLeft", bubbles: true })));
    act(() => void canvas.dispatchEvent(new dom.window.KeyboardEvent("keydown", { key: "ArrowUp", bubbles: true })));
    assert.deepEqual(xy(div), [x + 64, y + 64]);

    // The ? sheet (or any dialog) is open: + − 0 1 don't move the board behind it.
    const dialog = document.body.appendChild(document.createElement("div"));
    dialog.setAttribute("role", "dialog");
    for (const k of ["+", "-", "0", "1"]) {
      key(k);
      assert.equal(zoomText(div), "100%", `${k} does nothing`);
    }
    dialog.remove();
    key("+");
    assert.equal(zoomText(div), "125%");
  } finally {
    done();
  }
});

test("a mouse wheel's ⌘/Ctrl notch zooms one step, about ×1.28, not the whole range", async () => {
  sessionStorage.clear();
  const { default: LiveViewPage } = await mod("/src/pages/LiveView.tsx");
  const { div, done } = await render((R) => h(R, null, h(LiveViewPage)));
  try {
    const canvas = div.querySelector("[data-board-canvas]")!;
    act(() => void canvas.dispatchEvent(new dom.window.WheelEvent("wheel", { deltaY: -100, ctrlKey: true, cancelable: true })));
    assert.ok(Math.abs(scaleOf(div) - Math.exp(0.25)) < 1e-9);
  } finally {
    done();
  }
});

test("on a phone: the Lead is a row with its name and state, no hub lines, frames 372px wide and Fit alone", async () => {
  sessionStorage.clear();
  media.add("(max-width: 639px)");
  const { default: LiveViewPage } = await mod("/src/pages/LiveView.tsx");
  const { div, done } = await render((R) => h(R, null, h(LiveViewPage)));
  try {
    const loft = div.querySelector('section[aria-label="loft"]') as HTMLElement;
    assert.equal(loft.style.width, "372px");
    const lead = loft.querySelector("a[data-hub]")!;
    assert.match(lead.textContent!, /^Lead.*Idle/, "its name and state chip beside the sticker");
    assert.equal(loft.querySelector("svg path[data-tone]"), null, "no hub lines");
    const zoom = div.querySelector('[role="group"][aria-label="Zoom"]')!;
    assert.deepEqual([...zoom.querySelectorAll("button")].map((b) => b.getAttribute("aria-label")), ["Fit all teams"]);
    assert.match(zoom.className, /h-11/, "44px high");
  } finally {
    done();
    media.delete("(max-width: 639px)");
  }
});

test("with reduced motion, Fit and zoom to a team jump instead of gliding", async () => {
  sessionStorage.clear();
  media.add("(prefers-reduced-motion: reduce)");
  const { default: LiveViewPage } = await mod("/src/pages/LiveView.tsx");
  const { div, done } = await render((R) => h(R, null, h(LiveViewPage)));
  try {
    const fit = scaleOf(div);
    key("+", 2);
    key("1");
    assert.equal(scaleOf(div), fit, "Fit at once");
    key("-", 3);
    act(() => caption(div).click());
    assert.equal(scaleOf(div), 1, "the team at once");
  } finally {
    done();
    media.delete("(prefers-reduced-motion: reduce)");
  }
});

test("with no agents, the empty panel sits on the canvas with no zoom control and no counts", async () => {
  const { agentsList } = await mod("/src/hooks/lists.ts");
  agentsList.set(() => []);
  const { default: LiveViewPage } = await mod("/src/pages/LiveView.tsx");
  const { div, done } = await render((R) => h(R, null, h(LiveViewPage)));
  try {
    assert.match(div.textContent!, /No agents yet\.Create one on the Agents page: it shows here with its team\./);
    assert.equal(div.querySelector('[aria-label="Zoom"]'), null);
    assert.doesNotMatch(div.querySelector("h1")!.textContent!, /working/);
  } finally {
    done();
    agentsList.set(() => AGENTS);
  }
});

test("a Needs you card's link opens Needs you on its item: scrolled to and ringed", async () => {
  const { default: NeedsYouPage } = await mod("/src/pages/NeedsYou.tsx");
  const { div, done } = await render((R) => h(R, { initialEntries: ["/needs-you?item=permission%3Ap1"] }, h(NeedsYouPage)));
  try {
    const items = [...div.querySelectorAll("li[data-needs-you]")];
    assert.deepEqual(items.map((i) => i.getAttribute("data-picked")), [null, "true"]);
    assert.match(items[1].className, /ring-fg-3/);
    assert.doesNotMatch(items[1].className, /opacity-60/, "picked, a seen item isn't faded");
  } finally {
    done();
  }
});

test("?team= (the link from an agent's chat) glides the board to that team and rings its frame for 2 s; a team that's gone leaves the board at Fit", async () => {
  const board = (div: Element) => (div.querySelector("[data-board]") as HTMLElement).style.transform;
  const lit = (div: Element) => [...div.querySelectorAll("section[data-lit]")].map((f) => f.getAttribute("aria-label"));
  const { default: LiveViewPage } = await mod("/src/pages/LiveView.tsx");
  // Where a click on acme's caption takes the board, from Fit.
  sessionStorage.clear();
  let { div, done } = await render((R) => h(R, { initialEntries: ["/live"] }, h(LiveViewPage)));
  const fit = board(div);
  act(() => (div.querySelector('section[aria-label="acme"] button[data-caption]') as HTMLElement).click());
  await glided();
  const acme = board(div);
  assert.notEqual(acme, fit);
  assert.deepEqual(lit(div), [], "a plain link rings nothing");
  done();

  sessionStorage.clear();
  ({ div, done } = await render((R) => h(R, { initialEntries: ["/live?team=acme"] }, h(LiveViewPage))));
  try {
    await glided();
    assert.equal(board(div), acme, "the board glides to acme as its caption would");
    assert.deepEqual(lit(div), ["acme"]);
    assert.match(div.querySelector("section[data-lit] > div")!.className, /ring-2 ring-accent/);
    await act(() => new Promise((r) => setTimeout(r, 2000)));
    assert.deepEqual(lit(div), [], "the ring goes after 2 s");
    assert.equal(board(div), acme, "and the board stays on the team");
  } finally {
    done();
  }

  sessionStorage.clear();
  ({ div, done } = await render((R) => h(R, { initialEntries: ["/live?team=gone"] }, h(LiveViewPage))));
  try {
    await glided();
    assert.equal(board(div), fit, "a team that's gone: Fit");
    assert.deepEqual(lit(div), []);
  } finally {
    done();
  }
});

// #1026: Live view has no tab or setting. A saved "Show Live view" either way is ignored; /live opens it with the Agents tab lit.
for (const saved of [false, true]) {
  test(`with "Show Live view" saved ${saved ? "on" : "off"} from before, /live opens Live view under a lit Agents tab, with no Live view tab and a back link`, async () => {
    showLiveView = saved;
    const { default: App } = await mod("/src/App.tsx");
    const { div, done } = await render((R) => h(R, { initialEntries: ["/live"] }, h(App)));
    try {
      assert.equal(div.querySelector('header a[aria-label="Live view"]'), null, "no Live view tab");
      assert.ok(div.querySelector("main h1")?.textContent?.includes("Live view"));
      const agents = div.querySelector('header nav a[aria-label="Agents"]')!;
      assert.equal(agents.getAttribute("aria-current"), "page", "the Agents tab is lit");
      assert.ok(agents.hasAttribute("data-tab"), "and the nav's sliding pill finds it");
      const back = div.querySelector('main a[href="/agents"]')!;
      assert.match(back.textContent!, /Agents/);
    } finally {
      done();
      showLiveView = false;
    }
  });
}

test("/live opens Live view even with the settings unreadable, and Home's Open live view always shows", async () => {
  settingsFail = true;
  const { default: App } = await mod("/src/App.tsx");
  const live = await render((R) => h(R, { initialEntries: ["/live"] }, h(App)));
  try {
    assert.ok(live.div.querySelector("main h1")?.textContent?.includes("Live view"));
  } finally {
    live.done();
  }
  const home = await render((R) => h(R, { initialEntries: ["/"] }, h(App)));
  try {
    assert.equal(home.div.querySelector('section[aria-label="Live work"] a[href="/live"]')?.textContent, "Open live view");
  } finally {
    home.done();
    settingsFail = false;
  }
});

test("the tab labels hide below lg and the bar tightens below 24rem, with or without the Simulator tab", async () => {
  const tabs = async (sim: boolean) => {
    showSimulator = sim;
    const { default: App } = await mod("/src/App.tsx");
    const { div, done } = await render((R) => h(R, { initialEntries: ["/"] }, h(App)));
    try {
      const ts = [...div.querySelectorAll("header nav a[data-tab]")];
      return [ts.map((t) => t.getAttribute("aria-label")), [...new Set(ts.map((t) => t.querySelector("span:last-child")!.className))], div.querySelector("header nav")!.className.match(/max-\[(\d+)rem\]:gap-0/)?.[1]];
    } finally {
      done();
      showSimulator = false;
    }
  };
  assert.deepEqual(await tabs(true), [["Home", "Projects", "Agents", "Issues", "Saved", "Simulator"], ["max-lg:hidden"], "24"]);
  assert.deepEqual(await tabs(false), [["Home", "Projects", "Agents", "Issues", "Saved"], ["max-lg:hidden"], "24"]);
});

test("the Agents header: its title, the total and working counts and the Live view link; on a phone the same line sits under the chat header", async () => {
  const { default: App } = await mod("/src/App.tsx");
  const { div, done } = await render((R) => h(R, { initialEntries: ["/agents"] }, h(App)));
  try {
    const aside = div.querySelector("main aside")!;
    assert.equal(aside.querySelector("h1")!.textContent, "Agents");
    assert.ok(aside.querySelector('button[aria-label="New agent"]'), "New agent stays");
    // 8 agents, some running (an earlier test starts one more): the working count is in the accent.
    const working = aside.textContent!.match(/8 total · (\d) working/)![1];
    assert.ok(+working > 0);
    assert.equal([...aside.querySelectorAll("span")].find((s) => s.textContent === `${working} working`)!.className, "text-accent");
    // It opens on the open agent's team.
    const link = aside.querySelector('a[href^="/live"]')!;
    assert.match(link.getAttribute("href")!, /^\/live\?team=./);
    assert.equal(link.textContent!.trim(), "Live view");
    assert.ok(link.querySelector("svg"), "with the Live view icon");
    assert.match(link.parentElement!.className, /flex-wrap/, "it drops under the counts when the column is narrow");
    assert.equal(div.querySelector('header nav a[aria-label="Agents"]')!.getAttribute("aria-current"), "page");

    const phone = div.querySelector('[data-testid="phone-agent-counts"]')!;
    assert.ok(phone, "the phone's line");
    assert.match(phone.className, /(^| )md:hidden( |$)/, "only below 768 px");
    assert.ok(!phone.closest("aside"), "outside the roster a phone hides");
    assert.equal(phone.previousElementSibling?.querySelector('[data-testid="chat-header-actions"]') !== null, true, "right under the chat header");
    assert.match(phone.querySelector('a[href^="/live"]')!.className, /hit-44/, "with a 44px hit area");
    assert.match(phone.textContent!, new RegExp(`8 total · ${working} working`));
  } finally {
    done();
  }
});

test("nobody working: the count isn't drawn in the accent", async () => {
  const { AgentCounts } = await mod("/src/pages/agents/AgentCounts.tsx");
  const { div, done } = await render((R) => h(R, null, h(AgentCounts, { total: 0, working: 0 })));
  try {
    assert.equal(div.textContent!.replace(/\s+/g, " ").trim(), "0 total · 0 working Live view");
    assert.equal([...div.querySelectorAll("span")].find((s) => s.textContent === "0 working")!.className, "");
  } finally {
    done();
  }
});
