// Dialogs never wait behind static text (#913): skeleton rows while they load, the error when the load failed. In jsdom against a fake API.
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { JSDOM } from "jsdom";
import { createServer, type ViteDevServer } from "vite";
import { act, createElement as h, type ReactNode } from "react";

const dom = new JSDOM("<!doctype html><body></body>", { url: "http://localhost/", pretendToBeVisual: true });
Object.assign(globalThis, { window: dom.window, document: dom.window.document, IS_REACT_ACT_ENVIRONMENT: true });
for (const k of ["HTMLElement", "Node", "Event", "MouseEvent", "KeyboardEvent", "CustomEvent", "localStorage", "matchMedia", "getComputedStyle"]) Object.assign(globalThis, { [k]: (dom.window as any)[k] });
Object.assign(globalThis, { EventSource: class { addEventListener() {} removeEventListener() {} close() {} }, ResizeObserver: class { observe() {} unobserve() {} disconnect() {} } });

const TASK = {
  id: "t1", title: "Dialogs show work", description: "", labels: [], owner: "", state: "open", github: null, kind: "work", status: "ready", priority: "normal",
  project: "loft", agent_id: null, parent_id: null, depends_on: [], due_at: null, created_by: "user", note: "", summary: "", error: "",
  created_at: "", updated_at: "", started_at: null, completed_at: null,
};

// Each URL answers from `routes`: a body, or a status to fail with, or a promise the test settles itself.
const fail = (status: number, error: string) => new Response(JSON.stringify({ error }), { status });
let issues: Promise<Response> | Response = new Response("[]");
let comments: Response = fail(500, "comments are down");
let commands: Response = fail(500, "commands are down");
// The other lists, for the tests that hold or fail them.
let agents: Promise<Response> | Response | null = null;
let repos: Promise<Response> | Response = new Response("[]");
const give = (r: Promise<Response> | Response) => (r instanceof Response ? r.clone() : r);
globalThis.fetch = (async (url: string) => {
  if (url.endsWith("/api/issues")) return issues;
  if (agents && url.endsWith("/api/agents")) return give(agents);
  if (url.endsWith("/api/repos")) return give(repos);
  if (url.includes("/comments")) return comments.clone();
  if (url.endsWith("/agents/a1/commands")) return commands.clone();
  if (url.endsWith("/api/agents")) return new Response(JSON.stringify([{ id: "a1", name: "Dev", project: "loft", team: "" }]));
  if (url.endsWith("/info")) return new Response(JSON.stringify({ platform: "macos", features: [] }));
  return new Response("[]");
}) as typeof fetch;

let vite: ViteDevServer;
let IssueModal: (p: object) => ReactNode;
let HelpMenu: (p: object) => ReactNode;
let tasksList: { reload: () => Promise<void> };
let MemoryRouter: (p: object) => ReactNode;
let createRoot: typeof import("react-dom/client").createRoot;
before(async () => {
  ({ createRoot } = await import("react-dom/client"));
  vite = await createServer({ logLevel: "silent", appType: "custom", server: { middlewareMode: true, hmr: false } });
  ({ IssueModal } = await vite.ssrLoadModule("/src/pages/Tasks.tsx"));
  ({ HelpMenu } = await vite.ssrLoadModule("/src/components/HelpMenu.tsx"));
  ({ tasksList } = await vite.ssrLoadModule("/src/hooks/lists.ts"));
  ({ MemoryRouter } = await vite.ssrLoadModule("/test/withRouter.ts"));
});
after(() => vite.close());

/** The app's modules loaded afresh, so its shared lists (agents, issues) start empty again. */
async function fresh(path: string) {
  vite.moduleGraph.invalidateAll();
  return vite.ssrLoadModule(path);
}
/** A request the test answers itself: `answer` settles it. */
function held() {
  let answer!: (r: Response) => void;
  const p = new Promise<Response>((r) => (answer = r));
  return { p, answer: (r: Response) => act(async () => answer(r)) };
}

const settle = () => act(() => new Promise((r) => setTimeout(r, 50)));
function render(node: ReactNode) {
  const div = document.body.appendChild(document.createElement("div"));
  act(() => createRoot(div).render(h(MemoryRouter as any, { initialEntries: ["/agents/a1"] }, node)));
  return div;
}
const dialog = () => document.querySelector('[role="dialog"]')!;
const click = (el: Element) => act(() => void el.dispatchEvent(new dom.window.MouseEvent("click", { bubbles: true })));

test("the issue modal shows skeleton rows while the issues load, the error when they fail, then the thread's error", async () => {
  let answer!: (r: Response) => void;
  issues = new Promise((r) => (answer = r));
  render(h(IssueModal as any, { id: "t1", onClose: () => {} }));
  await settle();
  assert.ok(dialog().querySelectorAll(".skeleton").length >= 4, "skeleton rows shaped like an issue");
  assert.doesNotMatch(dialog().textContent!, /Loading…/);

  await act(async () => answer(fail(500, "the server is down")));
  await settle();
  assert.equal(dialog().querySelectorAll(".skeleton").length, 0);
  assert.match(dialog().textContent!, /Couldn't load the issue: the server is down/);

  // The list loads after all; the thread's own request fails and says so instead of "Nothing yet".
  issues = new Response(JSON.stringify([TASK]));
  await act(() => tasksList.reload());
  await settle();
  assert.match(dialog().textContent!, /Dialogs show work/);
  assert.match(dialog().textContent!, /Couldn't load the thread: comments are down/);
  assert.doesNotMatch(dialog().textContent!, /Nothing yet/);
  document.body.innerHTML = "";
});

test("the issue modal can be closed while it loads and when it failed: on a phone it fills the screen", async () => {
  const { IssueModal } = await fresh("/src/pages/Tasks.tsx");
  const req = held();
  issues = req.p;
  let closed = 0;
  render(h(IssueModal as any, { id: "t1", onClose: () => closed++ }));
  await settle();
  assert.ok(dialog().querySelector(".skeleton"));
  click(dialog().querySelector('button[aria-label="Close"]')!);
  assert.equal(closed, 1);

  await req.answer(fail(500, "the server is down"));
  await settle();
  assert.match(dialog().textContent!, /Couldn't load the issue: the server is down\. Close and open it again to retry\./);
  click(dialog().querySelector('button[aria-label="Close"]')!);
  assert.equal(closed, 2);
  document.body.innerHTML = "";
});

test("the switcher shows skeleton rows while the agents load, the error when they fail", async () => {
  const { Switcher } = await fresh("/src/components/Shortcuts.tsx");
  const req = held();
  agents = req.p;
  render(h(Switcher as any, { onClose: () => {} }));
  const div = document.body;
  await settle();
  assert.equal(div.querySelectorAll('[aria-label="Loading agents"] .skeleton').length, 3);
  await req.answer(fail(500, "agents are down"));
  await settle();
  assert.equal(div.querySelectorAll(".skeleton").length, 0);
  assert.match(div.textContent!, /Couldn't load agents\./);
  agents = null;
  document.body.innerHTML = "";
});

test("Attach an issue shows skeleton rows while the issues load, the error when they fail", async () => {
  const { TaskPicker } = await fresh("/src/pages/agents/TaskPicker.tsx");
  const req = held();
  issues = req.p;
  const div = render(h(TaskPicker as any, { agents: [], onPick: () => {}, onClose: () => {} }));
  await settle();
  assert.equal(div.querySelectorAll('[aria-label="Loading issues"] .skeleton').length, 3);
  await req.answer(fail(500, "issues are down"));
  await settle();
  assert.equal(div.querySelectorAll(".skeleton").length, 0);
  assert.match(div.textContent!, /Couldn't load issues: issues are down/);
  document.body.innerHTML = "";
});

test("the role picker shows skeleton rows while the team's templates load, the error when they fail", async () => {
  const { RoleField } = await fresh("/src/pages/agents/RolePicker.tsx");
  const lib = await vite.ssrLoadModule("/src/lib/newAgent.ts");
  dom.window.Element.prototype.scrollIntoView = () => {};
  const props = { form: lib.EMPTY_FORM, current: lib.BLANK_CUSTOM, team: [], solo: [lib.BLANK_CUSTOM], onPick: () => {} };
  const div = document.body.appendChild(document.createElement("div"));
  const root = createRoot(div);
  act(() => root.render(h(RoleField as any, { ...props, error: null })));
  click(document.querySelector('button[aria-haspopup="dialog"]')!);
  assert.equal(dialog().querySelectorAll(`[aria-label="Loading the team's templates"] .skeleton`).length, 3);
  act(() => root.render(h(RoleField as any, { ...props, error: "Couldn't load the templates: offline" })));
  assert.equal(dialog().querySelectorAll(".skeleton").length, 0);
  assert.match(dialog().textContent!, /Couldn't load the templates: offline/);
  act(() => root.unmount());
  document.body.innerHTML = "";
});

test("Export to docs shows a skeleton for the project select while the projects load, the error when they fail", async () => {
  const { ExportDialog } = await fresh("/src/pages/Saved.tsx");
  const req = held();
  repos = req.p;
  render(h(ExportDialog as any, { id: 1, onDone: () => {}, onClose: () => {} }));
  await settle();
  assert.ok(dialog().querySelector('.skeleton[aria-label="Loading projects"]'));
  assert.equal(dialog().querySelector('select[aria-label="Project"]'), null);
  await req.answer(fail(500, "repos are down"));
  await settle();
  assert.equal(dialog().querySelectorAll(".skeleton").length, 0);
  assert.match(dialog().textContent!, /repos are down/);
  repos = new Response("[]");
  document.body.innerHTML = "";
});

test("Chat commands says when the commands didn't load, instead of an empty list", async () => {
  const div = render(h(HelpMenu as any, { live: true }));
  await settle();
  click(div.querySelector('button[aria-label="Help"]')!);
  click([...div.querySelectorAll('[role="menuitem"]')].find((i) => i.textContent!.trim().startsWith("Chat commands"))!);
  await settle();
  assert.match(dialog().textContent!, /Couldn't load the commands: commands are down/);
  assert.equal(dialog().querySelectorAll(".skeleton").length, 0);
  document.body.innerHTML = "";
});

test("the Issues page shows skeleton cards while the issues load, the error with Try again when they fail (#928)", async () => {
  const { default: TasksPage } = await fresh("/src/pages/Tasks.tsx");
  const req = held();
  issues = req.p;
  const div = render(h(TasksPage as any));
  await settle();
  const busy = div.querySelector('[aria-busy="true"][aria-label="Loading the issues"]');
  assert.ok(busy, "a busy board");
  assert.ok(busy!.querySelectorAll(".skeleton").length > 5, "skeleton cards");
  assert.doesNotMatch(div.textContent!, /Loading…/);
  assert.doesNotMatch(div.textContent!, /\d+ open/, "no count while loading");
  assert.ok(div.querySelector('.skeleton[aria-label="Loading the count"]'), "a skeleton bar for the count");
  await req.answer(fail(500, "issues are down"));
  await settle();
  assert.doesNotMatch(div.textContent!, /\d+ open/, "no count after a failed load");
  assert.equal(div.querySelectorAll('[aria-label="Loading the count"]').length, 0);
  assert.equal(div.querySelectorAll('[aria-label="Loading the issues"]').length, 0);
  assert.match(div.textContent!, /Couldn't load the issues: issues are down/);
  issues = new Response(JSON.stringify([TASK]));
  await click([...div.querySelectorAll("button")].find((b) => b.textContent === "Try again")!);
  await settle();
  assert.doesNotMatch(div.textContent!, /Couldn't load the issues/);
  assert.match(div.textContent!, /Dialogs show work/);
  assert.match(div.textContent!, /1 open/);
  issues = new Response("[]");
  document.body.innerHTML = "";
});
