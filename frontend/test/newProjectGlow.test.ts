// New project's glow (#940): wider than the dialog's box, it sits in its own clip layer, so the box is no wider than
// what it shows and can't be swiped sideways. jsdom has no layout: the PR measures the widths. In jsdom, the API hangs.
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { JSDOM } from "jsdom";
import { createServer, type ViteDevServer } from "vite";
import { act, createElement as h } from "react";

const dom = new JSDOM("<!doctype html><body></body>", { url: "http://localhost/projects", pretendToBeVisual: true });
Object.assign(globalThis, { window: dom.window, document: dom.window.document, IS_REACT_ACT_ENVIRONMENT: true });
for (const k of ["HTMLElement", "Node", "Event", "MouseEvent", "KeyboardEvent", "localStorage", "getComputedStyle"]) Object.assign(globalThis, { [k]: (dom.window as any)[k] });
Object.assign(globalThis, { EventSource: class { addEventListener() {} removeEventListener() {} close() {} }, ResizeObserver: class { observe() {} unobserve() {} disconnect() {} } });
Object.assign(dom.window.HTMLElement.prototype, { scrollIntoView() {} });
globalThis.fetch = (() => new Promise(() => {})) as typeof fetch;

let vite: ViteDevServer;
before(async () => {
  vite = await createServer({ logLevel: "silent", appType: "custom", server: { middlewareMode: true, hmr: false } });
});
after(() => vite.close());

test("New project's glow is clipped to the dialog's box", async () => {
  const { createRoot } = await import("react-dom/client");
  const { MemoryRouter } = await vite.ssrLoadModule("/test/withRouter.ts");
  const { NewProjectDialog } = await vite.ssrLoadModule("/src/pages/NewProjectDialog.tsx");
  const div = document.body.appendChild(document.createElement("div"));
  const root = createRoot(div);
  act(() => root.render(h(MemoryRouter, null, h(NewProjectDialog, { projectsDir: "~/projects", onClose() {} }))));
  await act(() => new Promise((r) => setTimeout(r, 50)));
  try {
    const glow = div.querySelector('[role="dialog"] .blur-2xl');
    assert.ok(glow, "the dialog has its glow");
    assert.ok(glow!.parentElement!.matches("[aria-hidden].absolute.inset-0.overflow-hidden"), "the glow is clipped to the box");
  } finally {
    act(() => root.unmount());
  }
});
