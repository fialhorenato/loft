// The clean log in jsdom: it can be closed while a clean runs, and it never looks frozen.
import { after, afterEach, before, beforeEach, mock, test } from "node:test";
import assert from "node:assert/strict";
import { JSDOM } from "jsdom";
import { createServer, type ViteDevServer } from "vite";
import { act, createElement as h, type ReactNode } from "react";

const dom = new JSDOM("<!doctype html><body></body>", { url: "http://localhost/", pretendToBeVisual: true });
Object.assign(globalThis, { window: dom.window, document: dom.window.document, IS_REACT_ACT_ENVIRONMENT: true });
for (const k of ["HTMLElement", "Node", "Event", "KeyboardEvent"]) Object.assign(globalThis, { [k]: (dom.window as any)[k] });

let vite: ViteDevServer;
let CleanLogView: (p: object) => ReactNode;
let createRoot: typeof import("react-dom/client").createRoot;
before(async () => {
  ({ createRoot } = await import("react-dom/client"));
  vite = await createServer({ logLevel: "silent", appType: "custom", server: { middlewareMode: true, hmr: false } });
  ({ CleanLogView } = await vite.ssrLoadModule("/src/components/CleanLog.tsx"));
});
// A fixed clock, so the dialog's timer reads the same however slow the run is.
const NOW = Date.parse("2026-12-03T12:00:00Z");
beforeEach(() => mock.timers.enable({ apis: ["Date", "setInterval"], now: NOW }));
// Unmounted after each test, even a failed one: the dialog is portalled to <body>, so one left behind would be the
// next test's `[role="dialog"]`; and a mounted timer would keep the run alive.
const mounted: (() => void)[] = [];
afterEach(() => {
  mounted.splice(0).forEach((u) => u());
  mock.timers.reset();
});
after(() => vite.close());

function mount(el: ReactNode) {
  const root = createRoot(document.body.appendChild(document.createElement("div")));
  act(() => root.render(el));
  mounted.push(() => act(() => root.unmount()));
}
const at = new Date(NOW - 252_000).toISOString();
const sweep = { at, what: "Daily sweep", title: "Daily sweep…", running: true, lines: [], skipped: [], freed_bytes: 0, removed: 0, failed: 0 };
const name = (id: string) => id;

test("while it runs: the run line and skeleton rows, and Esc, ✕ and Hide close it", () => {
  let closed = 0;
  mount(h(CleanLogView, { log: sweep, name, onClose: () => closed++ }));
  const box = document.querySelector('[role="dialog"]')!;
  assert.equal(box.querySelector('[role="status"]')?.textContent, "Checking…");
  assert.match(box.textContent ?? "", /4m 12s/);
  act(() => mock.timers.tick(1000));
  assert.match(box.textContent ?? "", /4m 13s/);
  assert.equal(box.querySelectorAll(".skeleton").length, 3);
  act(() => window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true })));
  const button = (label: string) => [...box.querySelectorAll("button")].find((b) => (b.getAttribute("aria-label") ?? b.textContent) === label)!;
  act(() => button("Close").click());
  assert.equal(button("Hide").disabled, false);
  act(() => button("Hide").click());
  assert.equal(closed, 3);
});

test("once it ends, the run line says how long it took", () => {
  const ended_at = new Date(Date.parse(at) + 252_000).toISOString();
  mount(h(CleanLogView, { log: { ...sweep, running: false, title: "Daily sweep", ended_at }, name, onClose: () => {} }));
  const box = document.querySelector('[role="dialog"]')!;
  assert.match(box.querySelector('[role="status"]')?.textContent ?? "", /^Done in 4m 12s · /);
  assert.equal(box.querySelectorAll(".skeleton").length, 0);
  assert.ok([...box.querySelectorAll("button")].some((b) => b.textContent === "Done"));
});

test("the running title has no ellipsis: the run line already says it's working", () => {
  mount(h(CleanLogView, { log: sweep, name, onClose: () => {} }));
  assert.equal(document.querySelector('[role="dialog"] h3')?.textContent, "Daily sweep");
});

test("when Loft stops answering mid-run, it says so and stops spinning, with Done", () => {
  let closed = 0;
  mount(h(CleanLogView, { log: sweep, name, lost: true, onClose: () => closed++ }));
  const box = document.querySelector('[role="dialog"]')!;
  assert.equal(box.querySelector('[role="status"]')?.textContent, "Lost touch with Loft");
  assert.equal(box.querySelector(".animate-star, .motion-safe\\:animate-star"), null);
  assert.doesNotMatch(box.textContent ?? "", /4m 1\ds/);
  assert.equal(box.querySelectorAll(".skeleton").length, 0);
  const done = [...box.querySelectorAll("button")].find((b) => b.textContent === "Done")!;
  assert.equal(done.disabled, false);
  act(() => done.click());
  assert.equal(closed, 1);
});
