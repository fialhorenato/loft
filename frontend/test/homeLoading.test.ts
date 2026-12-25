// While the Home and Stats panels load, each skeleton tells a screen reader what is loading (#936), as the #926 dialogs
// do: `aria-busy` and a label naming the panel. Each panel alone (the page's WebGL flock can't run in jsdom),
// in jsdom against an API that never answers.
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { JSDOM } from "jsdom";
import { createServer, type ViteDevServer } from "vite";
import { act, createElement as h } from "react";

const dom = new JSDOM("<!doctype html><body></body>", { url: "http://localhost/", pretendToBeVisual: true });
Object.assign(globalThis, { window: dom.window, document: dom.window.document, IS_REACT_ACT_ENVIRONMENT: true });
for (const k of ["HTMLElement", "Node", "Event", "MouseEvent", "localStorage", "getComputedStyle", "requestAnimationFrame", "cancelAnimationFrame"]) Object.assign(globalThis, { [k]: (dom.window as any)[k] });
const matchMedia = (query: string) => ({ matches: false, media: query, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {} });
Object.assign(dom.window, { matchMedia });
Object.assign(globalThis, { matchMedia, EventSource: class { addEventListener() {} removeEventListener() {} close() {} }, ResizeObserver: class { observe() {} unobserve() {} disconnect() {} } });
globalThis.fetch = (() => new Promise(() => {})) as typeof fetch;

let vite: ViteDevServer;
before(async () => {
  vite = await createServer({ logLevel: "silent", appType: "custom", server: { middlewareMode: true, hmr: false } });
});
after(() => { vite.close(); dom.window.close(); });

/** One Home panel, as it looks before the API answers. */
async function render(file: string, name: string, props: object = {}) {
  const { createRoot } = await import("react-dom/client");
  const { MemoryRouter } = await vite.ssrLoadModule("/test/withRouter.ts");
  const mod = await vite.ssrLoadModule(file);
  const div = document.body.appendChild(document.createElement("div"));
  const root = createRoot(div);
  act(() => root.render(h(MemoryRouter, null, h(mod[name], props))));
  await act(() => new Promise((r) => setTimeout(r, 50)));
  return { div, root };
}
const busy = (div: Element) => [...div.querySelectorAll('[aria-busy="true"]')].filter((e) => e.querySelector(".skeleton")).map((e) => e.getAttribute("aria-label"));

const PANELS: [string, string, object, string[]][] = [
  ["/src/pages/home/ForYou.tsx", "ForYou", {}, ["Loading For you"]],
  ["/src/pages/home/LiveWork.tsx", "LiveWork", {}, ["Loading Live work"]],
  ["/src/pages/home/ActiveProjects.tsx", "ActiveProjects", { deliveries: null }, ["Loading Active projects"]],
  // The Stats tab: the week's tiles, then its charts.
  ["/src/pages/home/Stats.tsx", "Stats", {}, ["Loading this week's numbers", "Loading What the team worked on", "Loading Commits per week", "Loading Velocity", "Loading Runs and cost by agent"]],
];
for (const [file, name, props, labels] of PANELS) {
  test(`${name} says what is loading`, async () => {
    const { div, root } = await render(file, name, props);
    try {
      assert.deepEqual(busy(div), labels);
      assert.equal(div.querySelectorAll('[aria-label="Loading"]').length, 0, "no bare Loading");
    } finally {
      // Unmounted, the panels' timers stop and the run can end.
      act(() => root.unmount());
      div.remove();
    }
  });
}
