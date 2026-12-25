// A failed load shows its error with Try again, never an empty list or an endless skeleton (get-loft/loft#635), in
// jsdom with `api` stubbed: Autonomy, Memory, the Inspector's workspace and its size, Projects and Clean. Clean's Delete selected asks first.
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { JSDOM } from "jsdom";
import { createServer, type ViteDevServer } from "vite";
import { act, createElement as h, type ReactNode } from "react";

const dom = new JSDOM("<!doctype html><body></body>", { url: "http://localhost/", pretendToBeVisual: true });
Object.assign(globalThis, { window: dom.window, document: dom.window.document, IS_REACT_ACT_ENVIRONMENT: true });
for (const k of ["HTMLElement", "Node", "Event", "MouseEvent", "KeyboardEvent", "CustomEvent", "localStorage", "matchMedia"]) Object.assign(globalThis, { [k]: (dom.window as any)[k] });
Object.assign(globalThis, { EventSource: class { addEventListener() {} removeEventListener() {} close() {} }, ResizeObserver: class { observe() {} disconnect() {} } });

let vite: ViteDevServer;
let api: any;
let MemoryRouter: (p: object) => ReactNode;
let createRoot: typeof import("react-dom/client").createRoot;
before(async () => {
  ({ createRoot } = await import("react-dom/client"));
  vite = await createServer({ logLevel: "silent", appType: "custom", server: { middlewareMode: true, hmr: false } });
  ({ api } = await vite.ssrLoadModule("/src/lib/api.ts"));
  for (const k of Object.keys(api)) api[k] = () => Promise.resolve(null);
  ({ MemoryRouter } = await vite.ssrLoadModule("/test/withRouter.ts"));
});
after(() => vite.close());

const agent = { id: "a1", name: "Dev", builtin: false, interval_minutes: 60, quiet_hours: [], heartbeat: { probes: [] }, wakes: [], schedules: [] };
const flush = () => act(async () => {});
async function render(el: ReactNode) {
  const div = document.body.appendChild(document.createElement("div"));
  const root = createRoot(div);
  await act(async () => root.render(h(MemoryRouter as any, {}, el)));
  await flush();
  return { div, unmount: () => act(() => root.unmount()) };
}
const button = (div: Element, text: string) => [...div.querySelectorAll("button")].find((b) => b.textContent?.trim() === text);
const alert = (div: Element) => div.querySelector('[role="alert"]')?.textContent ?? null;

/** Fails the first `n` calls, then answers `ok`; counts calls. */
function failsThen<T>(n: number, ok: T) {
  const f = Object.assign(() => (f.calls++ < n ? Promise.reject(new Error("server down")) : Promise.resolve(ok)), { calls: 0 });
  return f;
}

/** The page shows the error with Try again; Try again asks again and the error goes. */
async function triesAgain(div: Element, said: RegExp, calls: () => number) {
  assert.match(alert(div) ?? "", said);
  assert.match(alert(div) ?? "", /server down/);
  const again = button(div, "Try again");
  assert.ok(again, "Try again beside the error");
  const before = calls();
  await act(async () => again!.click());
  await flush();
  assert.equal(calls(), before + 1, "Try again loads again");
  assert.equal(button(div, "Try again"), undefined);
  assert.equal(alert(div), null);
}

test("ErrorLine with onRetry shows Try again beside the error, and nothing without one", async () => {
  const { ErrorLine } = await vite.ssrLoadModule("/src/components/Callout.tsx");
  let n = 0;
  const { div } = await render(h(ErrorLine, { error: "Couldn't load", onRetry: () => n++ }));
  assert.equal(alert(div), "Couldn't load");
  await act(async () => button(div, "Try again")!.click());
  assert.equal(n, 1);
  assert.equal((await render(h(ErrorLine, { error: null, onRetry: () => {} }))).div.innerHTML, "");
});

test("Autonomy: a failed heartbeat load says so with Try again, not an endless skeleton", async () => {
  const beats = failsThen(1, { beats: [] });
  api.heartbeats = beats;
  const { AutonomyTab } = await vite.ssrLoadModule("/src/pages/agents/AutonomyTab.tsx");
  const { div, unmount } = await render(h(AutonomyTab, { agent }));
  await triesAgain(div, /Couldn't load the heartbeat's activity/, () => beats.calls);
  assert.match(div.textContent!, /No checks yet/);
  unmount();
});

test("Memory: a failed load says so with Try again, not 'Nothing remembered yet'", async () => {
  const mems = failsThen(1, []);
  api.memories = mems;
  api.memoryStatus = () => Promise.resolve({ embeddings: "off" });
  const { MemoryTab } = await vite.ssrLoadModule("/src/pages/agents/MemoryTab.tsx");
  const { div, unmount } = await render(h(MemoryTab, { agent }));
  assert.doesNotMatch(div.textContent!, /Nothing remembered yet/);
  await triesAgain(div, /Couldn't load the memories/, () => mems.calls);
  assert.match(div.textContent!, /Nothing remembered yet/);
  unmount();
});

test("Inspector workspace: a failed file list says so with Try again", async () => {
  const files = failsThen(1, []);
  api.files = files;
  const { FilesTab } = await vite.ssrLoadModule("/src/pages/agents/Inspector.tsx");
  const { div, unmount } = await render(h(FilesTab, { agent: { ...agent, workspace: "/w", running: true } }));
  await triesAgain(div, /Couldn't list the workspace/, () => files.calls);
  assert.match(div.textContent!, /Empty\./);
  unmount();
});

test("Projects: a failed read of the projects folder says so with Try again, not skeleton cards", async () => {
  let answer = (_: unknown[]) => {};
  const repos = Object.assign(() => (repos.calls++ === 0 ? Promise.reject(new Error("server down")) : new Promise((ok) => (answer = ok))), { calls: 0 });
  api.repos = repos;
  api.github = () => Promise.resolve({});
  const { default: ProjectsPage } = await vite.ssrLoadModule("/src/pages/Projects.tsx");
  const { div, unmount } = await render(h(ProjectsPage));
  assert.equal(div.querySelectorAll(".skeleton").length, 0);
  await triesAgain(div, /Couldn't read the projects folder/, () => repos.calls);
  assert.equal(div.querySelectorAll(".skeleton").length, 6, "while it reads again: the skeleton cards, as before the first answer");
  await act(async () => answer([]));
  assert.equal(div.querySelectorAll(".skeleton").length, 0);
  unmount();
});

test("Memory: a failed load of the forgotten memories says so with Try again, not 'Nothing forgotten'", async () => {
  const ended = failsThen(1, []);
  api.memories = () => Promise.resolve([]);
  api.endedMemories = ended;
  api.memoryStatus = () => Promise.resolve({ embeddings: "off" });
  const { MemoryTab } = await vite.ssrLoadModule("/src/pages/agents/MemoryTab.tsx");
  const { div, unmount } = await render(h(MemoryTab, { agent }));
  await act(async () => button(div, "Forgotten and replaced")!.click());
  await flush();
  assert.doesNotMatch(div.textContent!, /Nothing forgotten/);
  await triesAgain(div, /Couldn't load the forgotten memories/, () => ended.calls);
  assert.match(div.textContent!, /Nothing forgotten/);
  unmount();
});

test("Memory: a failed reload of the forgotten memories says so above the list it couldn't refresh", async () => {
  const old = { id: 3, title: "Use yarn", content: "", tags: "", created_at: new Date().toISOString(), valid_to: new Date().toISOString(), end_reason: "forgotten", type: "feedback", source: "user", use_count: 0 };
  let n = 0;
  // The first load answers, the reload fails, Try again answers.
  api.memories = () => Promise.resolve([]);
  api.endedMemories = () => (n++ === 1 ? Promise.reject(new Error("server down")) : Promise.resolve([old]));
  const { MemoryTab } = await vite.ssrLoadModule("/src/pages/agents/MemoryTab.tsx");
  const { div, unmount } = await render(h(MemoryTab, { agent }));
  const toggle = () => act(async () => button(div, "Forgotten and replaced")!.click());
  await toggle();
  await flush();
  assert.match(div.textContent!, /Use yarn/);
  await toggle();
  await toggle();
  await flush();
  assert.match(div.textContent!, /Use yarn/, "the last list stays");
  await triesAgain(div, /Couldn't load the forgotten memories/, () => n);
  assert.match(div.textContent!, /Use yarn/);
  unmount();
});

test("Inspector: a failed workspace size says so with Try again, not '…' forever", async () => {
  const size = failsThen(1, { bytes: 2048 });
  api.workspaceSize = size;
  const { WorkspaceSize } = await vite.ssrLoadModule("/src/pages/agents/Inspector.tsx");
  const { div, unmount } = await render(h(WorkspaceSize, { id: "a1" }));
  assert.doesNotMatch(div.textContent!, /…/);
  // No flex-1 around the error, so on a wide screen Try again sits next to it, not across a gap.
  assert.ok(!div.querySelector('[role="alert"]')!.parentElement!.classList.contains("flex-1"));
  await triesAgain(div, /Couldn't load the workspace size/, () => size.calls);
  assert.match(div.textContent!, /Takes 2(\.0)? KB on this Mac\./);
  unmount();
});

const sizes = { agents: [{ id: "a0", name: "Agent 0", bytes: 1, busy: false, processes: 0, notes_bytes: 0 }], free_bytes: 50e9, low_disk_bytes: 10e9, notes_warn_bytes: 1e9, sccache: { installed: false, bytes: 0, limit_bytes: 0 } };
const item = (n: number) => ({ agent: "a0", path: `/s/a0/b${n}`, rel: `b${n}`, name: `b${n}`, kind: "build", bytes: 2e9, changed: "", command: "", label: "", note: "", warning: "", ticked: true, blocked: "", opens: false, doubt: false, ignored: [], to_check: false });

test("Clean: a failed measure says so with Try again", async () => {
  const preview = failsThen(1, { items: [] });
  api.workspaces = () => Promise.resolve(sizes);
  api.leftRunning = () => Promise.resolve({});
  api.cleanPreview = preview;
  const { default: CleanPage } = await vite.ssrLoadModule("/src/pages/Clean.tsx");
  const { div, unmount } = await render(h(CleanPage));
  await triesAgain(div, /Couldn't measure the workspaces/, () => preview.calls);
  unmount();
});

test("Clean: Delete selected asks first; Cancel deletes nothing, Delete deletes what is ticked", async () => {
  const deleted: string[][] = [];
  api.workspaces = () => Promise.resolve(sizes);
  api.leftRunning = () => Promise.resolve({});
  api.cleanPreview = () => Promise.resolve({ items: [item(1), item(2)] });
  api.clean = (_: unknown, paths: string[]) => (deleted.push(paths), new Promise(() => {}));
  api.cleanLog = () => new Promise(() => {});
  const { default: CleanPage } = await vite.ssrLoadModule("/src/pages/Clean.tsx");
  const { div, unmount } = await render(h(CleanPage));
  await act(async () => button(div, "Delete selected")!.click());
  const dialog = () => document.querySelector('[role="dialog"]');
  assert.match(dialog()?.textContent ?? "", /Delete 2 items\?/);
  assert.match(dialog()!.textContent!, /This frees 4(\.0)? GB and can't be undone/);
  assert.equal(deleted.length, 0, "nothing goes before the answer");
  await act(async () => button(dialog()!, "Cancel")!.click());
  assert.equal(dialog(), null);
  assert.equal(deleted.length, 0);

  await act(async () => button(div, "Delete selected")!.click());
  await act(async () => button(dialog()!, "Delete")!.click());
  assert.deepEqual(deleted, [["/s/a0/b1", "/s/a0/b2"]]);
  unmount();
});
