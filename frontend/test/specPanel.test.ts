// A spec's page shows the design wait (#1124) only on a spec this Loft delivers, not on one another Owner does (#650, #1130), in jsdom against a fake API.
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { JSDOM } from "jsdom";
import { createServer, type ViteDevServer } from "vite";
import { act, createElement as h, type ReactNode } from "react";

const dom = new JSDOM("<!doctype html><body></body>", { url: "http://localhost/", pretendToBeVisual: true });
Object.assign(globalThis, { window: dom.window, document: dom.window.document, IS_REACT_ACT_ENVIRONMENT: true });
for (const k of ["HTMLElement", "Node", "Event", "MouseEvent", "KeyboardEvent", "CustomEvent", "localStorage", "matchMedia", "getComputedStyle"]) Object.assign(globalThis, { [k]: (dom.window as any)[k] });
Object.assign(globalThis, { EventSource: class { addEventListener() {} removeEventListener() {} close() {} }, ResizeObserver: class { observe() {} unobserve() {} disconnect() {} } });

// Who owns spec #60 on GitHub, as the spec's Delivery read says.
let owner: { owner: string | null; owner_is_you: boolean } = { owner: "pedro", owner_is_you: false };
const designWait = { tickets: ["octo/loft#61"], designer: { agent_id: "des", agent_name: "Designer" } };
globalThis.fetch = (async (url: string) => {
  const body = url.endsWith("/issues/spec-6/delivery") ? { state: "planned", started: false, ...owner, github_tickets: [], design_wait: designWait } : [];
  return new Response(JSON.stringify(body), { status: 200 });
}) as typeof fetch;

let vite: ViteDevServer;
let SpecPanel: (p: object) => ReactNode;
let MemoryRouter: (p: object) => ReactNode;
let createRoot: typeof import("react-dom/client").createRoot;
before(async () => {
  ({ createRoot } = await import("react-dom/client"));
  vite = await createServer({ logLevel: "silent", appType: "custom", server: { middlewareMode: true, hmr: false } });
  ({ SpecPanel } = await vite.ssrLoadModule("/src/pages/SpecViews.tsx"));
  ({ MemoryRouter } = await vite.ssrLoadModule("/test/withRouter.ts"));
});
after(() => vite.close());

const spec = {
  id: "spec-6", title: "Empty states", description: "", labels: ["spec"], owner: "", state: "open", kind: "work", status: "todo", priority: "normal",
  github: { repo: "octo/loft", number: 60, url: "", state: "open", updated_at: "", sub_total: 1 }, project: "loft", agent_id: null, parent_id: null,
  depends_on: [], due_at: null, created_by: "user", note: "", summary: "", error: "", created_at: "", updated_at: "", started_at: null, completed_at: null,
};
const summary = {
  repo: "octo/loft", spec: 60, spec_id: "spec-6", local: false, state: "planned", started: false, design_wait: designWait,
  tickets: [{ number: 61, title: "Empty state", state: "open", skipped: "" }],
};
const settle = () => act(() => new Promise((r) => setTimeout(r, 150)));
async function render() {
  const div = document.body.appendChild(document.createElement("div"));
  const root = createRoot(div);
  const props = { spec, tasks: [], deliveries: [summary], agentById: new Map(), openTicket: () => {}, reload: () => {} };
  act(() => root.render(h(MemoryRouter as any, {}, h(SpecPanel as any, props))));
  await settle();
  return { div, unmount: () => act(() => root.unmount()) };
}
const button = (el: Element, text: string) => [...el.querySelectorAll("button")].some((b) => b.textContent === text);

test("a spec another Owner delivers shows no design wait nor UI grill on its page, as it shows no Start delivery", async () => {
  owner = { owner: "pedro", owner_is_you: false };
  const { div, unmount } = await render();
  try {
    assert.ok(div.querySelector('[data-spec-owner="other"]'), div.textContent!);
    assert.ok(!div.querySelector("[data-design-wait]"), div.textContent!);
    assert.ok(!button(div, "UI grill") && !button(div, "Start delivery"), div.textContent!);
  } finally {
    unmount();
  }
});

test("once it's yours (Take over, or no other Owner), the page shows the design wait and its UI grill", async () => {
  owner = { owner: "octo-me", owner_is_you: true };
  const { div, unmount } = await render();
  try {
    assert.ok(div.querySelector("[data-design-wait]"), div.textContent!);
    assert.ok(button(div, "UI grill") && button(div, "Start delivery"), div.textContent!);
  } finally {
    unmount();
  }
});
