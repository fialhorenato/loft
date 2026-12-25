// The phone-width rules in jsdom, with `api` stubbed. jsdom has no layout, so the no-sideways-scroll rule is checked by
// what causes it: below the breakpoint every grid on Projects and the Project page has one `minmax(0, 1fr)` column
// (`grid-cols-1`), so a long commit truncates instead of widening the page. Small controls carry the 44px hit area.
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { JSDOM } from "jsdom";
import { createServer, type ViteDevServer } from "vite";
import { act, createElement as h, type ReactNode } from "react";

const dom = new JSDOM("<!doctype html><body></body>", { url: "http://localhost/", pretendToBeVisual: true });
Object.assign(globalThis, { window: dom.window, document: dom.window.document, IS_REACT_ACT_ENVIRONMENT: true });
for (const k of ["HTMLElement", "Node", "Event", "requestAnimationFrame", "cancelAnimationFrame"]) Object.assign(globalThis, { [k]: (dom.window as any)[k] });
Object.assign(globalThis, { EventSource: class { addEventListener() {} removeEventListener() {} close() {} } });

let vite: ViteDevServer;
let api: Record<string, unknown>;
before(async () => {
  vite = await createServer({ logLevel: "silent", appType: "custom", server: { middlewareMode: true, hmr: false } });
  ({ api } = await vite.ssrLoadModule("/src/lib/api.ts"));
});
// Unmounted at the end, so their timers (Active projects' clock, the agent panel's polls) let the run exit.
const roots: { unmount(): void }[] = [];
after(async () => {
  await act(async () => roots.forEach((r) => r.unmount()));
  await vite.close();
  dom.window.close();
});

const LONG = "a-very-long-commit-subject-without-spaces-that-would-push-the-page-sideways-on-a-phone".repeat(2);
const repo = {
  name: "harbor", path: "~/projects/harbor", branch: "main", remote: "git@github.com:octo/harbor.git", github: "octo/harbor",
  ahead: 0, behind: 0, staged: 0, modified: 0, untracked: 0, stashes: 0, branches: 1, total_commits: 4,
  last_commit: { hash: "a1c9f2e00", subject: LONG, author: "Rosa", timestamp: Date.now() / 1000 - 60 },
  daily: Array(182).fill(1), languages: [["TypeScript", 100]], contributors: [], sites: [], error: null,
};
const agent = { id: "a1", name: "Dev", builtin: false, interval_minutes: 60, quiet_hours: [], heartbeat: { probes: [] }, wakes: [],
  schedules: [{ id: "s1", prompt: "Review the open PRs", every: null, time: null, next_at: new Date(Date.now() + 3600e3).toISOString() }] };

/** Stubs every api call to never answer, then the given ones. */
function stub(answers: Record<string, unknown>) {
  for (const k of Object.keys(api)) api[k] = () => new Promise(() => {});
  for (const [k, v] of Object.entries(answers)) api[k] = () => Promise.resolve(v);
}
async function render(path: string, page: string, route = path) {
  const { createRoot } = await import("react-dom/client");
  const { MemoryRouter, Routes, Route } = await vite.ssrLoadModule("/test/withRouter.ts");
  const { default: Page } = await vite.ssrLoadModule(page);
  const div = document.body.appendChild(document.createElement("div"));
  const root = createRoot(div);
  roots.push(root);
  await act(async () => root.render(h(MemoryRouter, { initialEntries: [path] }, h(Routes, null, h(Route, { path: route, element: h(Page) })))));
  await act(async () => new Promise((r) => setTimeout(r, 20)));
  return div;
}
async function renderEl(el: ReactNode) {
  const { createRoot } = await import("react-dom/client");
  const div = document.body.appendChild(document.createElement("div"));
  const root = createRoot(div);
  roots.push(root);
  await act(async () => root.render(el));
  await act(async () => new Promise((r) => setTimeout(r, 20)));
  return div;
}
/** Grids with no column template below the breakpoint: their one column grows to fit its widest content. */
const growingGrids = (div: Element) =>
  [...div.querySelectorAll(".grid")].filter((g) => !g.className.split(/\s+/).some((c) => c.startsWith("grid-cols-"))).map((g) => g.className);
const hit44 = (el: Element | null | undefined) => !!el && el.classList.contains("hit-44");

test("Projects, its skeleton and the Project page use one column on a phone, so a long commit can't scroll them sideways", async () => {
  stub({});
  const skeleton = await render("/projects", "/src/pages/Projects.tsx");
  assert.ok(skeleton.querySelector(".skeleton"), "the skeleton shows");
  assert.deepEqual(growingGrids(skeleton), []);

  stub({ repos: [repo], github: {}, tasks: [], deliverySummaries: [], activity: { commits: [{ hash: "a1c9f2e00", subject: LONG, author: "Rosa", login: null, timestamp: Date.now() / 1000 - 60, insertions: 1, deletions: 0 }], contributors: [] } });
  await act(async () => (await vite.ssrLoadModule("/src/hooks/lists.ts")).reposList.reload());
  const projects = await render("/projects", "/src/pages/Projects.tsx");
  assert.match(projects.textContent ?? "", /a-very-long-commit/);
  assert.deepEqual(growingGrids(projects), []);
  const page = await render("/projects/harbor", "/src/pages/ProjectPage.tsx", "/projects/:name");
  assert.match(page.textContent ?? "", /a-very-long-commit/);
  assert.deepEqual(growingGrids(page), []);
});

test("Projects calms its cards under reduced motion, and its sort and Project settings' list and choices have 44px hit areas", async () => {
  stub({ repos: [repo], github: {}, tasks: [], deliverySummaries: [] });
  const projects = await render("/projects", "/src/pages/Projects.tsx");
  assert.ok(projects.firstElementChild?.classList.contains("motion-calm"));
  const sorts = projects.querySelectorAll("[data-tab]");
  assert.equal(sorts.length, 3);
  assert.ok([...sorts].every(hit44));
  stub({ repos: [repo], projectSettings: { project: "harbor", settings: [
    { key: "ci_mode", label: "CI mode", help: "When.", kind: "choice", default: "a", value: "a", changed: null, choices: [{ value: "a", label: "A", help: "" }, { value: "b", label: "B", help: "" }] },
  ] } });
  const settings = await render("/projects/harbor/settings/delivery", "/src/pages/ProjectSettings.tsx", "/projects/:name/settings/:page");
  const links = settings.querySelectorAll('nav[aria-label="Project settings"] a');
  assert.equal(links.length, 4);
  assert.ok([...links].every(hit44));
  const choices = settings.querySelectorAll("[data-tab]");
  assert.equal(choices.length, 2);
  assert.ok([...choices].every(hit44));
  assert.deepEqual(growingGrids(settings), [], "one column on a phone");

  stub({ repos: [repo], projectSettings: { project: "harbor", settings: [
    { key: "sccache", label: "Rust build cache", help: "Whether.", kind: "choice", default: "off", value: "off", changed: null, choices: [{ value: "off", label: "Off", help: "" }, { value: "on", label: "On", help: "" }] },
  ] } });
  const build = await render("/projects/harbor/settings/build", "/src/pages/ProjectSettings.tsx", "/projects/:name/settings/:page");
  assert.ok(hit44(build.querySelector('[role="switch"][aria-label="Rust build cache"]')), "a row's switch");
});

test("the help (?), the interview's Close and the Autonomy tab's Cancel have 44px hit areas", async () => {
  stub({ heartbeats: { beats: [] } });
  const { HelpHint } = await vite.ssrLoadModule("/src/components/HelpHint.tsx");
  const { InterviewView } = await vite.ssrLoadModule("/src/pages/agents/InterviewView.tsx");
  const { AutonomyTab } = await vite.ssrLoadModule("/src/pages/agents/AutonomyTab.tsx");
  const { MemoryRouter } = await vite.ssrLoadModule("/test/withRouter.ts");
  const help = await renderEl(h(HelpHint, { label: "Sweep" }, "Long text"));
  assert.ok(hit44(help.querySelector('button[aria-label="More about Sweep"]')));
  const interview = await renderEl(h(MemoryRouter, null, h(InterviewView, { agent, session: null })));
  // The interview is a dialog, drawn on `document.body`.
  assert.ok(interview && hit44(document.querySelector('button[aria-label="Close"][title="Close (Esc)"]')));
  const autonomy = await renderEl(h(MemoryRouter, null, h(AutonomyTab, { agent })));
  assert.ok(hit44(autonomy.querySelector('button[aria-label="Cancel"]')));
});

test("a memory's actions show on a phone, not only on hover, each in a 44px slot, and keep the Memory tab inside the screen", async () => {
  stub({ memories: [{ id: 7, title: "Use pnpm", content: "", tags: "", created_at: new Date().toISOString(), type: "feedback", source: "user", use_count: 0 }], memoryStatus: { embeddings: "ready" }, endedMemories: [] });
  const { MemoryTab } = await vite.ssrLoadModule("/src/pages/agents/MemoryTab.tsx");
  const div = await renderEl(h(MemoryTab, { agent }));
  const actions = ["Pin", "Edit", "History", "Forget"].map((l) => div.querySelector(`button[aria-label="${l}"]`)!);
  assert.ok(actions.every((b) => b.classList.contains("max-md:size-11")));
  const row = actions[0].closest("span.ml-auto")!;
  // Visible on a phone, by the same width rule as `hit-44`; the 44px slots hang into the gap and padding, so the card stays compact.
  assert.ok(row.classList.contains("max-md:opacity-100") && row.classList.contains("max-md:-my-2.5"));
  assert.ok(row.parentElement!.classList.contains("max-md:mt-2.5"));
  // What comes under them starts past the hang too, so they cover no Restore and no error.
  await act(async () => (actions[2] as HTMLElement).click());
  const history = div.querySelector("div.border-l")!;
  assert.ok(history?.classList.contains("max-md:mt-2.5"), "history starts past the actions");
  // Every tooltip opens leftwards from its control (right-0), so the rightmost, Forget's, can't widen the tab.
  const bubbles = actions.map((b) => b.nextElementSibling!);
  assert.ok(bubbles.every((t) => t.classList.contains("right-0") && !t.classList.contains("left-0")));
  assert.equal(div.innerHTML.includes("pointer-coarse"), false);
});

test("Active projects' rows are subgrids of the list, so on a phone each fact column fits its widest value", async () => {
  const repos = ["harbor", "a-project-with-a-long-name"].map((name) => ({ ...repo, name, modified: 14 }));
  stub({ repos, github: {} });
  await act(async () => (await vite.ssrLoadModule("/src/hooks/lists.ts")).reposList.reload());
  const { ActiveProjects } = await vite.ssrLoadModule("/src/pages/home/ActiveProjects.tsx");
  const { MemoryRouter } = await vite.ssrLoadModule("/test/withRouter.ts");
  const div = await renderEl(h(MemoryRouter, null, h(ActiveProjects, { deliveries: [] })));
  const list = div.querySelector('section[aria-label="Active projects"] ul')!;
  assert.ok(list, "the rows show");
  assert.ok(list.classList.contains("max-sm:grid-cols-[minmax(0,1fr)_auto_auto_auto]"));
  const rows = [...list.children];
  assert.equal(rows.length, 2);
  for (const li of rows) {
    for (const el of [li, li.querySelector("a")!]) assert.ok(el.classList.contains("grid-cols-subgrid") && el.classList.contains("col-span-full"));
  }
});

test("the Autonomy tab's stats wrap their label and value instead of cutting them off", async () => {
  stub({ heartbeats: { beats: [] } });
  const { AutonomyTab } = await vite.ssrLoadModule("/src/pages/agents/AutonomyTab.tsx");
  const { MemoryRouter } = await vite.ssrLoadModule("/test/withRouter.ts");
  const div = await renderEl(h(MemoryRouter, null, h(AutonomyTab, { agent })));
  const stats = [...div.querySelectorAll("div.font-mono.text-\\[15px\\]")];
  assert.ok(stats.length > 0, "the stats show");
  for (const value of stats) {
    const label = value.nextElementSibling!;
    assert.ok(!value.classList.contains("truncate") && value.classList.contains("break-words"), value.className);
    assert.ok(!label.classList.contains("truncate"), label.className);
  }
});

test("on a phone the (?) help gets a 32px slot and a Toggle keeps 6px under it, so its hit area covers no input", async () => {
  const { HelpHint } = await vite.ssrLoadModule("/src/components/HelpHint.tsx");
  const { Toggle } = await vite.ssrLoadModule("/src/components/Toggle.tsx");
  const help = await renderEl(h(HelpHint, { label: "Slot" }, "Long text"));
  assert.ok(help.querySelector('button[aria-label="More about Slot"]')!.classList.contains("max-md:m-[3px]"));
  const toggle = await renderEl(h(Toggle, { on: false, onChange: () => {}, label: "Sweep", hint: "Daily", help: "Long text" }));
  assert.ok(toggle.querySelector('button[aria-label="More about Sweep"]')!.closest("div")!.classList.contains("max-md:mb-1.5"));
});

test("the agent panel's six tabs spread with no gap on a phone, so Files fits at 320px", async () => {
  stub({});
  const { Inspector } = await vite.ssrLoadModule("/src/pages/agents/Inspector.tsx");
  const { MemoryRouter } = await vite.ssrLoadModule("/test/withRouter.ts");
  const div = await renderEl(h(MemoryRouter, null, h(Inspector, { agent: { ...agent, avatar: { svg: "<svg></svg>" }, prompt: "", personality: "", model: "opus", effort: "", role: "custom", projects: [] }, groups: [], projects: [], perms: [], onCleared: () => {} })));
  const files = div.querySelector('button[aria-label="Files"]')!;
  const row = files.closest("div.border-b")!;
  assert.equal(row.querySelectorAll("button[aria-label]").length >= 6, true);
  for (const c of ["max-md:gap-0", "max-md:justify-between", "max-md:px-1.5"]) assert.ok(row.classList.contains(c), c);
});

test("at 700px the agent panel's tabs spread like on a phone, so each 44px hit box stays off the next tab", async () => {
  stub({});
  const { Inspector } = await vite.ssrLoadModule("/src/pages/agents/Inspector.tsx");
  const { MemoryRouter } = await vite.ssrLoadModule("/test/withRouter.ts");
  const div = await renderEl(h(MemoryRouter, null, h(Inspector, { agent: { ...agent, avatar: { svg: "<svg></svg>" }, prompt: "", personality: "", model: "opus", effort: "", role: "custom", projects: [] }, groups: [], projects: [], perms: [], onCleared: () => {} })));
  // jsdom has no layout, so the width is checked by Tailwind's breakpoints: max-sm is below 640px, max-md below 768px,
  // the same rule as hit-44's (width < 48rem) in index.css.
  const css = (await import("node:fs")).readFileSync(new URL("../src/index.css", import.meta.url), "utf8");
  assert.match(css.slice(css.indexOf(".hit-44 {")), /^[^}]*@media \(width < 48rem\)/);
  const applies = (c: string, px: number) => !c.includes(":") || (c.startsWith("max-sm:") ? px < 640 : c.startsWith("max-md:") ? px < 768 : false);
  const at700 = (el: Element) => [...el.classList].filter((c) => applies(c, 700)).map((c) => c.replace(/^max-(sm|md):/, ""));
  const config = div.querySelector('button[aria-label="Config"]')!;
  assert.ok(hit44(config), "Config's hit box is 44px at 700px");
  const row = at700(config.closest('[role="tablist"]')!);
  assert.ok(row.includes("justify-between") && row.includes("gap-0"), `the row spreads at 700px: ${row.join(" ")}`);
});

test("at 320px the agent panel's tabs are icons on a phone, with Commands open or an Access badge, so Files stays in the row", async () => {
  stub({});
  const { Inspector } = await vite.ssrLoadModule("/src/pages/agents/Inspector.tsx");
  const { MemoryRouter } = await vite.ssrLoadModule("/test/withRouter.ts");
  const perms = [{ id: 1, status: "pending", tool: "Bash", input: {}, created_at: new Date().toISOString() }];
  const div = await renderEl(h(MemoryRouter, null, h(Inspector, { agent: { ...agent, avatar: { svg: "<svg></svg>" }, prompt: "", personality: "", model: "opus", effort: "", role: "custom", projects: [] }, groups: [], projects: [], perms, onCleared: () => {} })));
  const tab = (l: string) => div.querySelector(`button[aria-label="${l}"]`)!;
  await act(async () => (tab("Commands") as HTMLElement).click());
  // The open tab's name hides on a phone, and the badge sits on its icon instead of beside it.
  const name = [...tab("Commands").querySelectorAll("span")].find((s) => s.textContent === "Commands")!;
  assert.ok(name?.classList.contains("max-sm:hidden"), "Commands' name hides on a phone");
  const badge = [...tab("Access, 1 pending").querySelectorAll("span")].find((s) => s.textContent === "1")!;
  assert.ok(badge, "Access shows its badge");
  for (const c of ["max-sm:absolute", "max-sm:ml-0"]) assert.ok(badge.classList.contains(c), c);
  assert.ok(tab("Access, 1 pending").classList.contains("hit-44"), "the badge's tab is relative, and 44px to touch");
  assert.ok(tab("Files"), "Files is in the row");
});

test("the agent panel's tabs are a tablist that says which tab is open, and Access names its pending count", async () => {
  stub({});
  const { Inspector } = await vite.ssrLoadModule("/src/pages/agents/Inspector.tsx");
  const { MemoryRouter } = await vite.ssrLoadModule("/test/withRouter.ts");
  const perms = [1, 2].map((id) => ({ id, status: "pending", tool: "Bash", input: {}, created_at: new Date().toISOString() }));
  const div = await renderEl(h(MemoryRouter, null, h(Inspector, { agent: { ...agent, avatar: { svg: "<svg></svg>" }, prompt: "", personality: "", model: "opus", effort: "", role: "custom", projects: [] }, groups: [], projects: [], perms, onCleared: () => {} })));
  const tabs = [...div.querySelectorAll('[role="tablist"] [role="tab"]')] as HTMLElement[];
  assert.deepEqual(tabs.map((t) => t.getAttribute("aria-label")), ["Config", "Autonomy", "Access, 2 pending", "Memory", "Commands", "Files"]);
  const selected = () => tabs.filter((t) => t.getAttribute("aria-selected") === "true").map((t) => t.getAttribute("aria-label"));
  assert.deepEqual(selected(), ["Config"]);
  await act(async () => tabs[5].click());
  assert.deepEqual(selected(), ["Files"]);
  assert.ok(tabs.every((t) => t.classList.contains("hit-44")), "every tab gets a 44px hit area on a phone");
});

test("the Config tab's bottom: Workspace, Export and Danger zone under eyebrows, one button size, Save bar last (#1113)", async () => {
  stub({ workspaceSize: { bytes: 1.8e9 } });
  const { Inspector } = await vite.ssrLoadModule("/src/pages/agents/Inspector.tsx");
  const { MemoryRouter } = await vite.ssrLoadModule("/test/withRouter.ts");
  const div = await renderEl(h(MemoryRouter, null, h(Inspector, { agent: { ...agent, avatar: { svg: "<svg></svg>" }, prompt: "", personality: "", model: "opus", effort: "", role: "custom", projects: [] }, groups: [], projects: [], perms: [], onCleared: () => {} })));
  const save = [...div.querySelectorAll("button")].find((b) => b.textContent === "Save changes")!;
  const bar = save.closest(".sticky")!;
  const stack = bar.parentElement!;
  assert.ok(stack.classList.contains("space-y-6"), "every group sits in the one space-y-6 stack");
  assert.ok(stack.lastElementChild === bar, "the Save bar is the panel's footer");
  for (const c of ["bottom-0", "-mx-5", "-mb-5"]) assert.ok(bar.classList.contains(c), c);
  const groups = [...stack.children].map((g) => g.querySelector(".eyebrow")?.textContent);
  assert.deepEqual(groups.slice(-5, -1), ["Permission mode", "Workspace", "Export", "Danger zone"]);
  assert.match(div.textContent!, /Takes 1\.8 GB on this Mac\./);
  const bottom = [...stack.children].slice(-4, -1).flatMap((g) => [...g.querySelectorAll("a.btn, button.btn")]);
  assert.deepEqual(bottom.map((b) => b.textContent!.trim()), ["Clean workspace", "Export agent", "Clear chat history", "Delete agent"]);
  assert.ok(bottom.every((b) => ![...b.classList].some((c) => c.startsWith("text-["))), "one button size: plain btn");
});

test("the Import dialog's notes wrap a long name with no spaces, so the dialog can't scroll sideways on a phone", async () => {
  stub({});
  const { ImportAgentDialog } = await vite.ssrLoadModule("/src/pages/agents/ImportAgentDialog.tsx");
  const { agentFile } = await vite.ssrLoadModule("/src/lib/agentFile.ts");
  const name = "a-very-long-agent-name-without-any-spaces-".repeat(2);
  const text = JSON.stringify(agentFile({ ...agent, name, avatar: { svg: "<svg></svg>" }, prompt: "Hi\u200b.", personality: "", model: "opus", role: "dev" }));
  await renderEl(h(ImportAgentDialog, { agents: [{ name }], groups: [], projects: [], onClose: () => {}, onCreated: () => {} }));
  // The last file input: other tests' panels stay mounted.
  const input = [...document.body.querySelectorAll('input[type="file"][accept^=".json"]')].pop() as HTMLInputElement;
  Object.defineProperty(input, "files", { value: [{ size: text.length, text: async () => text }] });
  await act(async () => input.dispatchEvent(new window.Event("change", { bubbles: true })));
  await act(async () => new Promise((r) => setTimeout(r, 20)));
  const notes = [...document.body.querySelectorAll("div")].filter((d) => /^(An agent is already named|Removed 1 hidden)/.test(d.textContent ?? ""));
  assert.equal(notes.length, 2, "the twin note and the removed note both show");
  assert.ok(notes.every((d) => d.classList.contains("break-words")), "each note breaks a long word");
});
