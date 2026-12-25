// A standalone ticket's Delivery card waits while its UI grill (`/grill-ui #N`) runs (#586), in jsdom against a fake API.
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { JSDOM } from "jsdom";
import { createServer, type ViteDevServer } from "vite";
import { act, createElement as h, type ReactNode } from "react";

const dom = new JSDOM("<!doctype html><body></body>", { url: "http://localhost/", pretendToBeVisual: true });
Object.assign(globalThis, { window: dom.window, document: dom.window.document, IS_REACT_ACT_ENVIRONMENT: true });
for (const k of ["HTMLElement", "Node", "Event", "MouseEvent", "KeyboardEvent", "CustomEvent", "localStorage", "matchMedia"]) Object.assign(globalThis, { [k]: (dom.window as any)[k] });
Object.assign(globalThis, { EventSource: class { addEventListener() {} removeEventListener() {} close() {} } });

let delivery: object = {};
const posted: { url: string; body: any }[] = [];
globalThis.fetch = (async (url: string, init?: RequestInit) => {
  if (init?.method === "POST") {
    posted.push({ url, body: JSON.parse(String(init.body ?? "{}")) });
    return new Response(JSON.stringify({ ok: true, agent_id: "d1" }), { status: 200 });
  }
  const body = url.endsWith("/issues/t41/delivery") ? delivery : [];
  return new Response(JSON.stringify(body), { status: 200 });
}) as typeof fetch;

let vite: ViteDevServer;
let DeliveryCard: (p: object) => ReactNode;
let designWaitText: (tickets: string[], started: boolean) => string;
let designWaiting: (tickets: string[], started: boolean) => string;
let MemoryRouter: (p: object) => ReactNode;
let createRoot: typeof import("react-dom/client").createRoot;
before(async () => {
  ({ createRoot } = await import("react-dom/client"));
  vite = await createServer({ logLevel: "silent", appType: "custom", server: { middlewareMode: true, hmr: false } });
  ({ DeliveryCard } = await vite.ssrLoadModule("/src/pages/TaskActions.tsx"));
  ({ MemoryRouter } = await vite.ssrLoadModule("/test/withRouter.ts"));
  ({ designWaitText, designWaiting } = await vite.ssrLoadModule("/src/components/DesignWait.tsx"));
});
after(() => vite.close());

const task = { id: "t41", title: "Empty state", project: "app", labels: ["ui"], github: { repo: "octo/app", number: 41 } };
const settle = () => act(() => new Promise((r) => setTimeout(r, 100)));
async function render() {
  const div = document.body.appendChild(document.createElement("div"));
  const root = createRoot(div);
  act(() => root.render(h(MemoryRouter as any, {}, h(DeliveryCard as any, { task }))));
  await settle();
  return { div, unmount: () => act(() => root.unmount()) };
}
const startButton = (div: Element) => [...div.querySelectorAll("button")].find((b) => /Start delivery/.test(b.textContent ?? ""))!;

test("while a standalone ticket's UI grill runs, Start delivery waits and links to the Designer's chat", async () => {
  delivery = { state: "planned", started: false, standalone: true, ui_grill: { agent_id: "d1", agent_name: "Iris" } };
  const { div, unmount } = await render();
  const button = startButton(div);
  assert.equal(button.disabled, true);
  assert.equal(button.title, "Start delivery waits for Iris's UI grill: it starts once that grill ends or is stopped.");
  const link = div.querySelector("[data-ui-grill-hold]")!;
  assert.equal(link.textContent, "UI grill in progress · open Iris's chat");
  assert.equal(link.getAttribute("href"), "/agents/d1");
  unmount();
});

test("with no UI grill running, Start delivery can be pressed", async () => {
  delivery = { state: "planned", started: false, standalone: true, ui_grill: null };
  const { div, unmount } = await render();
  assert.equal(startButton(div).disabled, false);
  assert.equal(div.querySelector("[data-ui-grill-hold]"), null);
  unmount();
});

// #1124: with the LoftFlow's Design step on, a UI ticket with no approved design waits for it: Start delivery still
// starts, and the card says so first and offers the UI grill on the Designer.
const wait = { tickets: ["#41"], designer: { agent_id: "d1", agent_name: "Iris" } };

test("a UI ticket waiting for the design says so under Start delivery and offers the UI grill", async () => {
  delivery = { state: "planned", started: false, standalone: true, ui_grill: null, design_wait: wait };
  posted.length = 0;
  const { div, unmount } = await render();
  assert.equal(startButton(div).disabled, false, "Start delivery still starts it");
  const line = div.querySelector("[data-design-wait]")!;
  assert.match(line.textContent ?? "", /^This ticket waits for your design approval\. It starts once you approve the mockup in the UI grill\./);
  assert.doesNotMatch(div.textContent ?? "", /blocked|published/);
  const grill = [...line.querySelectorAll("button")].find((b) => b.textContent?.includes("UI grill"))!;
  await act(async () => grill.click());
  await settle();
  assert.deepEqual(posted.map((p) => [p.url, p.body.topic]), [["/api/agents/d1/ui-grill", "#41"]]);
  const link = [...line.querySelectorAll("a")].find((a) => a.textContent === "UI grill started · open Iris's chat")!;
  assert.equal(link.getAttribute("href"), "/agents/d1");
  assert.equal([...line.querySelectorAll("button")].length, 0, "the button goes once the grill started");
  assert.equal(link.className, "text-[12.5px] text-accent hover:underline", "the hold link's look, so a refresh doesn't swap it");
  unmount();
});

test("once started, the card names the waiting ticket, keeps the button, and says no agent is gone", async () => {
  delivery = { state: "running", started: true, standalone: true, state_line: { tone: "running", text: "Running." }, agent_id: null, design_wait: wait };
  const { div, unmount } = await render();
  const line = div.querySelector("[data-design-wait]")!;
  assert.match(line.textContent ?? "", /^#41 waits for your design approval\./);
  assert.ok([...line.querySelectorAll("button")].some((b) => b.textContent?.includes("UI grill")));
  assert.doesNotMatch(div.textContent ?? "", /agent building it is gone/);
  unmount();
});

test("once the UI grill started, the line stays without the button", async () => {
  delivery = { state: "running", started: true, standalone: true, state_line: { tone: "running", text: "Running." }, agent_id: null, design_wait: { tickets: ["#41"], designer: null } };
  const { div, unmount } = await render();
  const line = div.querySelector("[data-design-wait]")!;
  assert.equal(line.querySelectorAll("button").length, 0);
  unmount();
});

test("the line counts the UI tickets before the press and names them after", () => {
  assert.equal(designWaitText(["#41"], false), "1 UI ticket waits for your design approval. It starts once you approve the mockup in the UI grill.");
  assert.equal(designWaitText(["#41"], false, true), "This ticket waits for your design approval. It starts once you approve the mockup in the UI grill.");
  assert.equal(designWaitText(["#41", "#42"], false), "2 UI tickets wait for your design approval. They start once you approve the mockups in the UI grill.");
  assert.equal(designWaitText(["#41", "#42", "#43"], true), "#41, #42 and #43 wait for your design approval. They start once you approve the mockups in the UI grill.");
  assert.equal(designWaitText(["#41"], true), "#41 waits for your design approval. It starts once you approve the mockup in the UI grill.");
  // The end card's started link takes only who waits: a title with a full stop in it stays whole.
  assert.equal(designWaiting(["“Fix. Then ship”"], true), "“Fix. Then ship” waits for your design approval");
});
