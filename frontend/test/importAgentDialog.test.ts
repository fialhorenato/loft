// Import agent (#632): a file the dialog can't read shows an error instead of nothing. In jsdom.
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { JSDOM } from "jsdom";
import { createServer, type ViteDevServer } from "vite";
import { act, createElement as h, type ReactNode } from "react";

const dom = new JSDOM("<!doctype html><body></body>", { url: "http://localhost/", pretendToBeVisual: true });
Object.assign(globalThis, { window: dom.window, document: dom.window.document, IS_REACT_ACT_ENVIRONMENT: true });
for (const k of ["HTMLElement", "Node", "Event", "MouseEvent", "KeyboardEvent", "CustomEvent", "localStorage", "matchMedia", "getComputedStyle"]) Object.assign(globalThis, { [k]: (dom.window as any)[k] });
Object.assign(globalThis, { EventSource: class { addEventListener() {} removeEventListener() {} close() {} }, ResizeObserver: class { observe() {} unobserve() {} disconnect() {} } });
globalThis.fetch = (async () => new Response("[]")) as typeof fetch;

let vite: ViteDevServer;
let ImportAgentDialog: (p: object) => ReactNode;
let createRoot: typeof import("react-dom/client").createRoot;
before(async () => {
  ({ createRoot } = await import("react-dom/client"));
  vite = await createServer({ logLevel: "silent", appType: "custom", server: { middlewareMode: true, hmr: false } });
  ({ ImportAgentDialog } = await vite.ssrLoadModule("/src/pages/agents/ImportAgentDialog.tsx"));
});
after(() => vite.close());

test("a file whose reading throws shows an error, not nothing", async () => {
  const div = document.body.appendChild(document.createElement("div"));
  act(() => createRoot(div).render(h(ImportAgentDialog as any, { agents: [], groups: [], projects: [], onClose: () => {}, onCreated: () => {} })));
  const input = document.querySelector('input[type="file"]')!;
  const file = { size: 10, text: () => Promise.reject(new Error("the disk went away")) };
  Object.defineProperty(input, "files", { value: [file], configurable: true });
  await act(async () => {
    input.dispatchEvent(new dom.window.Event("change", { bubbles: true }));
    await new Promise((r) => setTimeout(r, 20));
  });
  assert.match(document.body.textContent ?? "", /Loft couldn't read this file as an agent file\./);
});
