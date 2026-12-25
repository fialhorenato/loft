// A probe or watch command's card in jsdom: allowing it is remembered for the agent, so it says Allow and Allowed,
// never "once"; every other card keeps Allow once and Allowed once.
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { JSDOM } from "jsdom";
import { createServer, type ViteDevServer } from "vite";
import { act, createElement as h, type ReactNode } from "react";

const dom = new JSDOM("<!doctype html><body></body>", { url: "http://localhost/", pretendToBeVisual: true });
Object.assign(globalThis, { window: dom.window, document: dom.window.document, IS_REACT_ACT_ENVIRONMENT: true });
for (const k of ["HTMLElement", "Node", "Event", "MouseEvent", "KeyboardEvent", "CustomEvent", "localStorage", "matchMedia"]) Object.assign(globalThis, { [k]: (dom.window as any)[k] });

let vite: ViteDevServer;
let PermissionCard: (p: object) => ReactNode;
let MemoryRouter: (p: object) => ReactNode;
let createRoot: typeof import("react-dom/client").createRoot;
before(async () => {
  ({ createRoot } = await import("react-dom/client"));
  vite = await createServer({ logLevel: "silent", appType: "custom", server: { middlewareMode: true, hmr: false } });
  ({ PermissionCard } = await vite.ssrLoadModule("/src/pages/agents/PermissionCard.tsx"));
  ({ MemoryRouter } = await vite.ssrLoadModule("/test/withRouter.ts"));
});
after(() => vite.close());

function render(req: object) {
  const div = document.body.appendChild(document.createElement("div"));
  const root = createRoot(div);
  act(() => root.render(h(MemoryRouter as any, {}, h(PermissionCard as any, { req }))));
  return { div, unmount: () => act(() => root.unmount()) };
}
const buttons = (div: Element) => [...div.querySelectorAll("button")].map((b) => b.textContent?.trim()).filter(Boolean);

const probe = { id: "p1", agent_id: "a1", tool_name: "Probe", input: { command: "gh pr checks 1003", description: "watch, every 5 min until its wake" }, reason: "Dev wants Loft to run this command.", status: "pending", source: "prompt", rule: "", created_at: new Date().toISOString() };
const bash = { ...probe, tool_name: "Bash", input: { command: "gh pr checks 1003" }, rule: "Bash(gh pr checks *)" };

test("a probe or watch card's button says Allow, and offers no Always allow", () => {
  const { div, unmount } = render(probe);
  assert.deepEqual(buttons(div), ["Allow", "Deny"]);
  unmount();
});

test("other cards keep Allow once", () => {
  const { div, unmount } = render(bash);
  assert.deepEqual(buttons(div).slice(0, 2), ["Allow once", "Always allow"]);
  unmount();
});

test("an allowed probe or watch reads Allowed; another card Allowed once", () => {
  for (const [req, label] of [[probe, "Allowed"], [bash, "Allowed once"]] as const) {
    const { div, unmount } = render({ ...req, status: "allowed_once" });
    const line = [...div.querySelectorAll("span")].map((s) => s.textContent).filter((t) => t?.startsWith("Allowed"));
    assert.deepEqual(line, [label], req.tool_name);
    unmount();
  }
});
