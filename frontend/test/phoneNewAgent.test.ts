// New agent on a phone (#929): the roster, and its New agent, is hidden below md, so the chat header has its own New agent
// (hidden from md up), which opens New agent and from it Choose a role. In jsdom against a fake API.
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { JSDOM } from "jsdom";
import { createServer, type ViteDevServer } from "vite";
import { act, createElement as h } from "react";

const dom = new JSDOM("<!doctype html><body></body>", { url: "http://localhost/agents/a1", pretendToBeVisual: true });
Object.assign(globalThis, { window: dom.window, document: dom.window.document, IS_REACT_ACT_ENVIRONMENT: true });
for (const k of ["HTMLElement", "Node", "Event", "MouseEvent", "KeyboardEvent", "CustomEvent", "localStorage", "matchMedia", "getComputedStyle"]) Object.assign(globalThis, { [k]: (dom.window as any)[k] });
Object.assign(globalThis, { EventSource: class { addEventListener() {} removeEventListener() {} close() {} }, ResizeObserver: class { observe() {} unobserve() {} disconnect() {} } });
Object.assign(dom.window.HTMLElement.prototype, { scrollIntoView() {} });
// jsdom has no matchMedia: nothing matches.
const matchMedia = (query: string) => ({ matches: false, media: query, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {} });
Object.assign(dom.window, { matchMedia });
Object.assign(globalThis, { matchMedia });

const AGENT = {
  id: "a1", name: "Dev", project: "loft", projects: ["loft"], group: "", personality: "", prompt: "", model: "", effort: "", interval_minutes: 0, quiet_hours: [],
  allowed_tools: [], disallowed_tools: [], mcp_servers: {}, permission_mode: "", subagent_model: "", max_subagents: null, role: "dev", avatar: { svg: "" },
  status: "idle", status_text: "", session_id: null, last_run_at: null, next_run_at: null, total_cost_usd: 0, created_at: "", running: false,
};
globalThis.fetch = (async (url: string) => {
  if (url.endsWith("/api/agents")) return new Response(JSON.stringify([AGENT]));
  if (url.endsWith("/info")) return new Response(JSON.stringify({ platform: "macos", features: [] }));
  if (url.includes("/grill")) return new Response("null");
  return new Response("[]");
}) as typeof fetch;

let vite: ViteDevServer;
before(async () => {
  vite = await createServer({ logLevel: "silent", appType: "custom", server: { middlewareMode: true, hmr: false } });
});
after(() => vite.close());

const settle = () => act(() => new Promise((r) => setTimeout(r, 50)));
const click = (el: Element) => act(() => void el.dispatchEvent(new dom.window.MouseEvent("click", { bubbles: true })));

test("with an agent, the chat header offers New agent on a phone, and it opens Choose a role", async () => {
  const { createRoot } = await import("react-dom/client");
  const { MemoryRouter, Routes, Route } = await vite.ssrLoadModule("/test/withRouter.ts");
  const { default: AgentsPage } = await vite.ssrLoadModule("/src/pages/agents/AgentsPage.tsx");
  const div = document.body.appendChild(document.createElement("div"));
  act(() => createRoot(div).render(h(MemoryRouter, { initialEntries: ["/agents/a1"] }, h(Routes, null, h(Route, { path: "/agents/:id", element: h(AgentsPage) })))));
  await settle();

  const buttons = [...div.querySelectorAll('button[aria-label="New agent"]')];
  // The roster's, for desktop: in the aside a phone hides.
  const roster = buttons.find((b) => b.closest("aside"));
  assert.ok(roster?.closest("aside")!.classList.contains("max-md:hidden"), "the roster's New agent, hidden on a phone with the roster");
  // The phone's: outside the roster, hidden from md up, so desktop is unchanged.
  const phone = buttons.find((b) => !b.closest("aside"));
  assert.ok(phone, "a New agent outside the roster");
  assert.ok(phone!.closest(".md\\:hidden"), "only on a phone");

  await click(phone!);
  await settle();
  const dialog = document.querySelector('[role="dialog"][aria-label="New agent"]');
  assert.ok(dialog, "New agent opens");
  // #940: the glow, wider than the box, sits in a clip layer, so the dialog can't be swiped sideways. Measured in the PR.
  const glow = dialog!.querySelector(".blur-2xl")!;
  assert.ok(glow.parentElement!.matches(".absolute.inset-0.overflow-hidden"), "the glow is clipped to the box");
  await click(dialog!.querySelector('button[aria-haspopup="dialog"]')!);
  await settle();
  assert.ok(document.querySelector('[role="dialog"][aria-label="Choose a role"]'), "Choose a role opens");
  document.body.innerHTML = "";
});

// #935: on a phone the chat header's buttons are 44px touch targets. Each sits in a 44px slot (the row's children) and
// carries `hit-44`, an invisible 44px box centered on it, so the icons stay small. jsdom has no layout: the screenshots
// in the PR measure it.
test("on a phone, every chat header button gets a 44px hit area in a 44px slot", async () => {
  const { createRoot } = await import("react-dom/client");
  const { MemoryRouter, Routes, Route } = await vite.ssrLoadModule("/test/withRouter.ts");
  const { default: AgentsPage } = await vite.ssrLoadModule("/src/pages/agents/AgentsPage.tsx");
  const div = document.body.appendChild(document.createElement("div"));
  act(() => createRoot(div).render(h(MemoryRouter, { initialEntries: ["/agents/a1"] }, h(Routes, null, h(Route, { path: "/agents/:id", element: h(AgentsPage) })))));
  await settle();

  const row = div.querySelector('[data-testid="chat-header-actions"]')!;
  assert.ok(row.classList.contains("max-md:*:min-w-11") && row.classList.contains("max-md:gap-0"), "44px slots, side by side");
  const labels = [...row.querySelectorAll("button")].map((b) => [b.getAttribute("aria-label"), b.classList.contains("hit-44")]);
  assert.deepEqual(labels, [["Wake", true], ["Clear context", true], ["New agent", true], ["Show agent settings", true]]);
  // Each button is its own slot: a bare button would be stretched to 44px instead.
  for (const child of row.children) assert.equal(child.tagName, "SPAN", "a Tip wraps each button");
  document.body.innerHTML = "";
});
