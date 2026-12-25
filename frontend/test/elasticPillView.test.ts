// The elastic pill (#612) in jsdom: a track of 3 tabs whose aria-pressed moves, and how the pill follows it.
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { JSDOM } from "jsdom";
import { createServer, type ViteDevServer } from "vite";
import { act, createElement as h } from "react";

const dom = new JSDOM("<!doctype html><body></body>", { url: "http://localhost/", pretendToBeVisual: true });
Object.assign(globalThis, { window: dom.window, document: dom.window.document, IS_REACT_ACT_ENVIRONMENT: true });
for (const k of ["HTMLElement", "Node", "Event"]) Object.assign(globalThis, { [k]: (dom.window as any)[k] });

// jsdom lays nothing out: the clip layer sits at x=8, 180.5px wide, and tab i at x=10 + 60i, 58.5px wide.
dom.window.HTMLElement.prototype.getBoundingClientRect = function (this: HTMLElement) {
  const tabs = [...(this.parentElement?.querySelectorAll(":scope > [data-tab]") ?? [])];
  const i = tabs.indexOf(this);
  const r = i < 0 ? { left: 8, width: 180.5 } : { left: 10 + 60 * i, width: 58.5 };
  return { ...r, x: r.left, y: 0, top: 0, bottom: 20, height: 20, right: r.left + r.width, toJSON() {} } as DOMRect;
};

let vite: ViteDevServer;
before(async () => {
  vite = await createServer({ logLevel: "silent", appType: "custom", server: { middlewareMode: true, hmr: false } });
});
after(() => vite.close());

test("the pill stays put at first, stretches between tabs, fades with no tab and jumps on a resize", async () => {
  const { createRoot } = await import("react-dom/client");
  const { ElasticPill } = await vite.ssrLoadModule("/src/components/ElasticPill.tsx");
  const track = (active: number | null) =>
    h("div", { className: "relative" }, h(ElasticPill, { className: "inset-y-0.5" }), ...[0, 1, 2].map((i) => h("button", { key: i, type: "button", "data-tab": true, "aria-pressed": i === active }, `Tab ${i}`)));
  const div = document.body.appendChild(document.createElement("div"));
  const root = createRoot(div);
  const show = (active: number | null) => act(async () => root.render(track(active)));
  const pill = () => div.querySelector<HTMLElement>(".elastic-pill")!;
  const state = () => ({
    mode: pill().dataset.mode,
    left: pill().style.left,
    right: pill().style.right,
    opacity: pill().style.opacity,
    dl: pill().style.getPropertyValue("--pill-dl"),
    dr: pill().style.getPropertyValue("--pill-dr"),
  });

  // First render: on tab 0 without animating, measured from the clip layer.
  await show(0);
  assert.deepEqual(state(), { mode: "still", left: "2px", right: "120px", opacity: "1", dl: "", dr: "" });

  // The same tab again changes nothing.
  pill().dataset.mode = "untouched";
  await show(0);
  assert.equal(pill().dataset.mode, "untouched");

  // Going right, the left edge trails.
  await show(2);
  assert.deepEqual(state(), { mode: "move", left: "122px", right: "0px", opacity: "1", dl: "110ms", dr: "0ms" });

  // No tab: it fades out where it stands, without stretching.
  await show(null);
  assert.deepEqual(state(), { mode: "fade", left: "122px", right: "0px", opacity: "0", dl: "110ms", dr: "0ms" });

  // A resize with no tab leaves it hidden.
  await act(async () => window.dispatchEvent(new dom.window.Event("resize")));
  assert.equal(pill().dataset.mode, "fade");
  assert.equal(pill().style.opacity, "0");

  // Back on a tab: it fades in there, without stretching from the old one.
  await show(1);
  assert.deepEqual(state(), { mode: "fade", left: "62px", right: "60px", opacity: "1", dl: "110ms", dr: "0ms" });

  // Going left, the right edge trails.
  await show(0);
  assert.deepEqual(state(), { mode: "move", left: "2px", right: "120px", opacity: "1", dl: "0ms", dr: "110ms" });

  // A resize puts it back on its tab without animating.
  await act(async () => window.dispatchEvent(new dom.window.Event("resize")));
  assert.equal(pill().dataset.mode, "still");
  assert.equal(pill().style.left, "2px");

  await act(async () => root.unmount());
});
