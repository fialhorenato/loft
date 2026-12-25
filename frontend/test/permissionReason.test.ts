// A permission's reason in jsdom: Loft's sentence plain, and only the agent's own words in quotes, in the chat's card and
// on the Needs you card (whose reason the server builds as the sentence, a line break, and the quoted words).
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { JSDOM } from "jsdom";
import { createServer, type ViteDevServer } from "vite";
import { act, createElement as h, type ReactNode } from "react";

const dom = new JSDOM("<!doctype html><body></body>", { url: "http://localhost/", pretendToBeVisual: true });
Object.assign(globalThis, { window: dom.window, document: dom.window.document, IS_REACT_ACT_ENVIRONMENT: true });
for (const k of ["HTMLElement", "Node", "Event", "MouseEvent", "KeyboardEvent", "CustomEvent", "localStorage", "matchMedia"]) Object.assign(globalThis, { [k]: (dom.window as any)[k] });

let vite: ViteDevServer;
let ItemCard: (p: object) => ReactNode;
let PermissionCard: (p: object) => ReactNode;
let MemoryRouter: (p: object) => ReactNode;
let createRoot: typeof import("react-dom/client").createRoot;
before(async () => {
  ({ createRoot } = await import("react-dom/client"));
  vite = await createServer({ logLevel: "silent", appType: "custom", server: { middlewareMode: true, hmr: false } });
  ({ ItemCard } = await vite.ssrLoadModule("/src/pages/NeedsYou.tsx"));
  ({ PermissionCard } = await vite.ssrLoadModule("/src/pages/agents/PermissionCard.tsx"));
  ({ MemoryRouter } = await vite.ssrLoadModule("/test/withRouter.ts"));
});
after(() => vite.close());

const reason = "Dev wants to merge the group Garden into the existing group Home.";
const said = "Dev wants to rename the group Garden to Home.";
function render(el: ReactNode) {
  const div = document.body.appendChild(document.createElement("div"));
  const root = createRoot(div);
  act(() => root.render(h(MemoryRouter as any, {}, el)));
  return { div, unmount: () => act(() => root.unmount()) };
}
/** The paragraphs that hold a text, as shown. */
const shown = (div: Element, part: string) => [...div.querySelectorAll("p")].filter((e) => e.textContent?.includes(part)).map((e) => e.textContent);

const req = { id: "p1", agent_id: "a1", tool_name: "SetGroup", input: { group: "Home", rename: "Garden" }, reason, said, status: "pending", source: "prompt", created_at: new Date().toISOString() };

test("the chat's permission card shows Loft's sentence plain and only the agent's reason in quotes", () => {
  const { div, unmount } = render(h(PermissionCard as any, { req }));
  assert.deepEqual(shown(div, "Garden"), [reason, `“${said}”`]);
  unmount();
});

test("a request_permission card is all the agent's words, so it stays quoted", () => {
  const { div, unmount } = render(h(PermissionCard as any, { req: { ...req, source: "request", said: undefined, reason: "I need to push." } }));
  assert.deepEqual(shown(div, "push"), ["“I need to push.”"]);
  unmount();
});

test("a past Kill or Checkout keeps its command on the compact history card; other tools' input stays hidden there", () => {
  const done = { ...req, status: "denied", said: undefined };
  for (const tool_name of ["Kill", "Checkout"]) {
    const reason = `Web QA runs powershell, which can stop any process, and Loft can't tell whose.`;
    const { div, unmount } = render(h(PermissionCard as any, { req: { ...done, tool_name, reason, input: { command: "pkill -f vite" } }, compact: true }));
    assert.equal(div.querySelector("pre")?.textContent, "pkill -f vite", tool_name);
    unmount();
  }
  const { div, unmount } = render(h(PermissionCard as any, { req: { ...done, tool_name: "Bash", input: { command: "ls" } }, compact: true }));
  assert.equal(div.querySelector("pre"), null);
  unmount();
});

test("a Kill's processes, Loft's reading of them, show under its command and never as the agent's quoted words", () => {
  const processes = "4242 (Reviewer's: claude --print), 77 (Loft: loft serve)";
  const reason = "Stops 2 processes Dev didn't start and that run outside its workspace.";
  const { div, unmount } = render(h(PermissionCard as any, { req: { ...req, tool_name: "Kill", reason, said: "", input: { command: "kill 4242 77", pids: [4242, 77], processes } } }));
  const line = div.querySelector("pre > span");
  assert.equal(line?.textContent, processes, "the processes are a second line in the command's box");
  assert.equal(div.querySelector("pre")?.textContent, `kill 4242 77${processes}`);
  // Quieter than the command, and wrapped between words: break-all split them at 390.
  // The box's break-all is inherited, so the line resets it.
  assert.deepEqual(["block", "break-words", "text-fg-3", "[word-break:normal]"].filter((c) => line!.classList.contains(c)), ["block", "break-words", "text-fg-3", "[word-break:normal]"]);
  assert.deepEqual(shown(div, "Stops"), [reason]);
  assert.equal([...div.querySelectorAll("p")].some((e) => e.textContent?.startsWith("“")), false);
  unmount();
});

test("the Needs you card keeps the server's line break between the sentence and the quoted words", () => {
  const text = `${reason}\n“${said}”`;
  const item = {
    id: "permission:p1", type: "permission", urgency: 3, agent: { id: "a1", name: "Dev" }, task_id: null, title: "Dev wants to use SetGroup",
    reason: text, text: "", created_at: new Date().toISOString(), age_seconds: 0, links: [], project: null, command: null, description: null,
    actions: [{ kind: "approve", label: "Allow once", method: "POST", path: "/api/permissions/p1", body: { decision: "allow_once" } }],
  };
  const { div, unmount } = render(h("ul", {}, h(ItemCard as any, { item, fresh: true, onDone: () => {} })));
  const p = [...div.querySelectorAll("p")].find((e) => e.textContent === text)!;
  assert.ok(p.classList.contains("whitespace-pre-line"));
  unmount();
});

test("a watch's or probe's card shows Loft's title, not the tool name; others keep Wants to use <tool>", () => {
  const head = (div: Element) => div.querySelector("#perm-p1 span")?.textContent;
  const watch = render(h(PermissionCard as any, { req: { ...req, tool_name: "Probe", title: "Dev wants to watch a command" } }));
  assert.equal(head(watch.div), "Dev wants to watch a command");
  const time = watch.div.querySelector("#perm-p1 span.ml-auto");
  assert.ok(time?.classList.contains("whitespace-nowrap") && time.classList.contains("shrink-0"), "the time stays on one line beside a long title");
  watch.unmount();
  const bash = render(h(PermissionCard as any, { req: { ...req, tool_name: "Bash" } }));
  assert.equal(head(bash.div), "Wants to use Bash");
  bash.unmount();
});
