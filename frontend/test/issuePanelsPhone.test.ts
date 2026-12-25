// The issue view's cards fit a phone (#997), in jsdom: below `sm` the hand-off text and agent picker each take their own
// row, Publish's button takes its own row at its natural width so the text keeps the width beside its icon, and
// Start delivery's, Blocked's, the closed-on-GitHub card's and a started Delivery's buttons go under their text; from
// `sm` up each is one row, as before.
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { JSDOM } from "jsdom";
import { createServer, type ViteDevServer } from "vite";
import { act, createElement as h, type ReactNode } from "react";

const dom = new JSDOM("<!doctype html><body></body>", { url: "http://localhost/", pretendToBeVisual: true });
Object.assign(globalThis, { window: dom.window, document: dom.window.document, IS_REACT_ACT_ENVIRONMENT: true });
for (const k of ["HTMLElement", "Node", "Event", "MouseEvent", "KeyboardEvent", "CustomEvent", "localStorage", "matchMedia"]) Object.assign(globalThis, { [k]: (dom.window as any)[k] });
Object.assign(globalThis, { EventSource: class { addEventListener() {} removeEventListener() {} close() {} } });

let delivery: object | null = null;
globalThis.fetch = (async (url: string) => new Response(JSON.stringify(url.endsWith("/delivery") ? delivery : []), { status: 200 })) as typeof fetch;

let vite: ViteDevServer;
let HandOffCard: (p: object) => ReactNode;
let PublishCard: (p: object) => ReactNode;
let DeliveryCard: (p: object) => ReactNode;
let StuckCard: (p: object) => ReactNode;
let ClosedOnGithubCard: (p: object) => ReactNode;
let MemoryRouter: (p: object) => ReactNode;
let createRoot: typeof import("react-dom/client").createRoot;
before(async () => {
  ({ createRoot } = await import("react-dom/client"));
  vite = await createServer({ logLevel: "silent", appType: "custom", server: { middlewareMode: true, hmr: false } });
  ({ HandOffCard, PublishCard, DeliveryCard, StuckCard, ClosedOnGithubCard } = await vite.ssrLoadModule("/src/pages/TaskActions.tsx"));
  ({ MemoryRouter } = await vite.ssrLoadModule("/test/withRouter.ts"));
});
after(() => vite.close());

test("on a phone the panel's text and the picker each take their own row, so the picker isn't clipped", () => {
  const div = document.body.appendChild(document.createElement("div"));
  const root = createRoot(div);
  const task = { id: "t1", title: "Fix it", project: "app", labels: [], github: { repo: "octo/app", number: 7 } };
  const agents = [{ id: "a1", name: "Loft Dev 2", role: "dev", project: "app", projects: ["app"] }];
  act(() => root.render(h(HandOffCard as any, { task, agents })));
  const row = div.querySelector("section > div")!;
  assert.match(row.className, /\bflex-wrap\b/);
  const text = [...row.children].find((c) => c.textContent?.includes("Hand this issue to an agent"))!;
  assert.deepEqual(text.className.split(" ").filter((c) => /basis|flex-1|min-w-0/.test(c)), ["min-w-0", "flex-1", "max-sm:basis-full"]);
  const picker = div.querySelector("select[aria-label='Agent to hand it to']")!;
  assert.ok(picker.classList.contains("max-sm:basis-full") && picker.classList.contains("min-w-0"), picker.className);
  act(() => root.unmount());
});

test("on a phone Publish's button takes its own row at its natural width and the text keeps the row beside its icon", () => {
  const div = document.body.appendChild(document.createElement("div"));
  const root = createRoot(div);
  const task = { id: "t2", title: "Fix it", project: "loft", labels: [], owner: "" };
  for (const repo of [undefined, "octo/loft"]) {
    act(() => root.render(h(PublishCard as any, { task, repo, onEdit: () => {} })));
    const row = div.querySelector("section > div")!;
    assert.match(row.className, /\bflex-wrap\b/);
    const text = [...row.children].find((c) => c.textContent?.includes("Publish as a GitHub issue"))!;
    assert.ok(text.classList.contains("flex-1") && text.classList.contains("min-w-0") && !text.className.includes("basis-full"), text.className);
    const button = [...row.querySelectorAll("button")].find((b) => b.textContent?.includes("Publish to GitHub"))!;
    assert.ok(!/basis|justify-center|w-full/.test(button.className), button.className);
    assert.equal(button.parentElement!.parentElement, row);
    assert.ok(button.parentElement!.classList.contains("max-sm:basis-full"), button.parentElement!.className);
  }
  act(() => root.unmount());
});

const settle = () => act(() => new Promise((r) => setTimeout(r, 100)));
async function render(card: ReactNode) {
  const div = document.body.appendChild(document.createElement("div"));
  const root = createRoot(div);
  act(() => root.render(h(MemoryRouter as any, {}, card)));
  await settle();
  return { div, unmount: () => act(() => root.unmount()) };
}
/** The block holding a card's heading, inside its wrapping row. */
const textOf = (div: Element, heading: RegExp) => {
  const row = div.querySelector("section > div")!;
  assert.match(row.className, /\bflex-wrap\b/);
  return [...row.children].find((c) => heading.test(c.firstElementChild?.textContent ?? ""))!;
};

test("on a phone Start delivery, Blocked and closed-on-GitHub put their buttons under the text, not beside it", async () => {
  const ticket = { id: "t3", title: "Drag", project: "app", labels: ["ready-for-agent"], status: "blocked", state: "open", error: "Needs a token.", github: { repo: "octo/app", number: 41, state: "closed" } };
  delivery = null;
  for (const [card, heading] of [
    [h(DeliveryCard as any, { task: ticket }), /^Start delivery$/],
    [h(StuckCard as any, { task: ticket, agents: [] }), /^Blocked/],
    [h(ClosedOnGithubCard as any, { task: ticket }), /^#41 was closed on GitHub$/],
  ] as const) {
    const { div, unmount } = await render(card);
    const text = textOf(div, heading);
    assert.ok(text.classList.contains("max-sm:basis-full") && text.classList.contains("flex-1"), `${heading}: ${text.className}`);
    unmount();
  }
});

test("on a phone a started Delivery's buttons take their own row, and leave no empty row when it has none", async () => {
  const ticket = { id: "t4", title: "Drag", project: "app", labels: ["ready-for-agent"], state: "open", github: { repo: "octo/app", number: 42, state: "open" } };
  delivery = { state: "stalled", started: true, state_line: { tone: "stalled", text: "Stalled: the run ended without its call." }, can_resume: true, agent_id: "a1", agent_name: "Loft Dev 2", pr: 12 };
  let { div, unmount } = await render(h(DeliveryCard as any, { task: ticket }));
  const header = div.querySelector("section[data-delivery-state] > div")!;
  assert.match(header.className, /\bflex-wrap\b/);
  // The buttons' wrapper is the header's last child, after the tone icon and the text.
  let buttons = header.lastElementChild!;
  assert.ok(buttons.classList.contains("max-sm:basis-full"), buttons.className);
  assert.deepEqual([...buttons.querySelectorAll("button")].map((b) => b.textContent?.trim()), ["Resume"]);
  unmount();

  delivery = { state: "running", started: true, state_line: { tone: "running", text: "Running." }, agent_id: "a1", agent_name: "Loft Dev 2", pr: 12 };
  ({ div, unmount } = await render(h(DeliveryCard as any, { task: ticket })));
  buttons = div.querySelector("section[data-delivery-state] > div")!.lastElementChild!;
  assert.equal(buttons.childElementCount, 0);
  assert.ok(buttons.classList.contains("empty:hidden"), buttons.className);
  unmount();
});
