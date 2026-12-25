// RunIndicator in jsdom: a screen reader hears what the run is doing, never each tick of its timer.
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { JSDOM } from "jsdom";
import { createServer, type ViteDevServer } from "vite";
import { act, createElement as h, type ReactNode } from "react";

const dom = new JSDOM("<!doctype html><body></body>", { url: "http://localhost/", pretendToBeVisual: true });
Object.assign(globalThis, { window: dom.window, document: dom.window.document, IS_REACT_ACT_ENVIRONMENT: true });
for (const k of ["HTMLElement", "Node", "Event"]) Object.assign(globalThis, { [k]: (dom.window as any)[k] });

let vite: ViteDevServer;
let RunIndicator: (p: object) => ReactNode;
let createRoot: typeof import("react-dom/client").createRoot;
before(async () => {
  ({ createRoot } = await import("react-dom/client"));
  vite = await createServer({ logLevel: "silent", appType: "custom", server: { middlewareMode: true, hmr: false } });
  ({ RunIndicator } = await vite.ssrLoadModule("/src/components/RunTimer.tsx"));
});
// Unmounted even when a test fails: a mounted timer would keep the run alive.
const mounted: (() => void)[] = [];
after(() => {
  mounted.forEach((u) => u());
  return vite.close();
});

function render(el: ReactNode) {
  const div = document.body.appendChild(document.createElement("div"));
  const root = createRoot(div);
  act(() => root.render(el));
  mounted.push(() => act(() => root.unmount()));
  return div;
}

test("while running, the one live region holds the status, and the timer is hidden from screen readers", () => {
  const div = render(h(RunIndicator, { running: true, startedAt: new Date(Date.now() - 42_000).toISOString(), status: "Preparing round 3…" }));
  const regions = div.querySelectorAll('[role="status"]');
  assert.equal(regions.length, 1);
  assert.equal(regions[0].textContent, "Preparing round 3…");
  const timer = [...div.querySelectorAll("span")].find((s) => /^\d+s$/.test(s.textContent ?? ""))!;
  assert.ok(timer.closest('[aria-hidden="true"]'), "the ticking timer is aria-hidden");
  assert.equal(timer.closest('[role="status"]'), null, "and outside the live region");
  assert.match(div.textContent ?? "", /✻\d+s · Preparing round 3…/);
});

test("a finished run announces its Done line", () => {
  const div = render(h(RunIndicator, { running: false, durationMs: 143_000, endedAt: new Date().toISOString() }));
  const regions = div.querySelectorAll('[role="status"]');
  assert.equal(regions.length, 1);
  assert.match(regions[0].textContent ?? "", /^Done in 2m 23s · /);
});
