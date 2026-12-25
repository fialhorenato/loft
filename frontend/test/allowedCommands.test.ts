// The Autonomy tab's allowed probe and watch commands, in jsdom: each is listed and removing one asks the server to.
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { JSDOM } from "jsdom";
import { createServer, type ViteDevServer } from "vite";
import { act, createElement as h, type ReactNode } from "react";

const dom = new JSDOM("<!doctype html><body></body>", { url: "http://localhost/", pretendToBeVisual: true });
Object.assign(globalThis, { window: dom.window, document: dom.window.document, IS_REACT_ACT_ENVIRONMENT: true });
for (const k of ["HTMLElement", "Node", "Event", "MouseEvent", "KeyboardEvent", "CustomEvent", "localStorage", "matchMedia"]) Object.assign(globalThis, { [k]: (dom.window as any)[k] });

let vite: ViteDevServer;
let AllowedCommands: (p: object) => ReactNode;
let createRoot: typeof import("react-dom/client").createRoot;
before(async () => {
  ({ createRoot } = await import("react-dom/client"));
  vite = await createServer({ logLevel: "silent", appType: "custom", server: { middlewareMode: true, hmr: false } });
  ({ AllowedCommands } = await vite.ssrLoadModule("/src/pages/agents/AutonomyTab.tsx"));
});
after(() => vite.close());

function render(commands?: string[]) {
  const div = document.body.appendChild(document.createElement("div"));
  const root = createRoot(div);
  const agent = { id: "a1", name: "Lead", heartbeat: { probes: [], ...(commands && { approved_commands: commands }) } };
  act(() => root.render(h(AllowedCommands as any, { agent })));
  return { div, unmount: () => act(() => root.unmount()) };
}

test("with none allowed, the section isn't there", () => {
  for (const commands of [undefined, []]) {
    const { div, unmount } = render(commands);
    assert.equal(div.innerHTML, "");
    unmount();
  }
});

test("each allowed command is listed, and removing one sends that exact command", async () => {
  const sent: { url: string; method?: string; body?: unknown }[] = [];
  globalThis.fetch = (async (url: string, init?: RequestInit) => {
    sent.push({ url, method: init?.method, body: init?.body && JSON.parse(String(init.body)) });
    return new Response(JSON.stringify({ ok: true }), { status: 200 });
  }) as typeof fetch;
  const { div, unmount } = render(["gh pr checks 1003", "gh run list --limit 1"]);
  assert.deepEqual([...div.querySelectorAll("code")].map((c) => c.textContent), ["$ gh pr checks 1003", "$ gh run list --limit 1"]);
  const remove = div.querySelector<HTMLButtonElement>('[aria-label="Remove allowed command: gh run list --limit 1"]')!;
  await act(async () => remove.click());
  assert.deepEqual(sent, [{ url: "/api/agents/a1/approved-commands", method: "DELETE", body: { command: "gh run list --limit 1" } }]);
  unmount();
});
