// Project settings as four pages in jsdom, with `api` stubbed: the old link opens Delivery, each page shows its own
// settings as rows that say "Loft's default" or who set them and when, and a row's control still saves the setting.
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { JSDOM } from "jsdom";
import { createServer, type ViteDevServer } from "vite";
import { act, createElement as h } from "react";

const dom = new JSDOM("<!doctype html><body></body>", { url: "http://localhost/", pretendToBeVisual: true });
Object.assign(globalThis, { window: dom.window, document: dom.window.document, IS_REACT_ACT_ENVIRONMENT: true });
for (const k of ["HTMLElement", "Node", "Event", "requestAnimationFrame", "cancelAnimationFrame"]) Object.assign(globalThis, { [k]: (dom.window as any)[k] });
Object.assign(globalThis, { EventSource: class { addEventListener() {} removeEventListener() {} close() {} } });
// The LoftFlow card reads two media queries (md, xl), which jsdom lacks: neither matches, as on a phone.
const matchMedia = (q: string) => ({ matches: false, media: q, addEventListener() {}, removeEventListener() {} });
Object.assign(dom.window, { matchMedia });
Object.assign(globalThis, { matchMedia, ResizeObserver: class { observe() {} unobserve() {} disconnect() {} } });

let vite: ViteDevServer;
before(async () => {
  vite = await createServer({ logLevel: "silent", appType: "custom", server: { middlewareMode: true, hmr: false } });
});
after(() => vite.close());

const ago = (days: number) => new Date(Date.now() - days * 86400_000).toISOString();
const choice = (key: string, label: string, value: string, choices: [string, string, string][], changed: unknown = null) => ({
  key, label, help: `${label} help. More about it.`, kind: "choice", default: choices[0][0], value, changed,
  choices: choices.map(([value, label, help]) => ({ value, label, help })),
});
const onOff = (key: string, label: string, value: string, changed: unknown = null) =>
  choice(key, label, value, [["off", "Off", `${label} is off.`], ["on", "On", `${label} is on.`]], changed);
const team = (key: string, label: string) => choice(key, label, "", [["", "Each agent's own", "New agents start on their template's."], ["opus", "Opus", "Most capable."]]);

// The server's 13 settings, in its order.
const settings = () => [
  choice("ci_mode", "CI mode", "per_ticket", [["per_ticket", "Per ticket", "Each ticket closes only once its CI is green."], ["at_the_end", "At the end", "Checked once at the end."]]),
  { key: "base_branch", label: "Base branch", help: "The branch the next spec PRs start from. Deliveries under way keep theirs.", kind: "branch", default: "", value: "", choices: [], changed: null },
  { key: "ticket_reviewers", label: "Ticket reviewers", help: "Who reviews each ticket.", kind: "reviewers", default: [], value: [], choices: [], changed: null, reviewers: [] },
  { key: "max_rounds", label: "Rounds of changes", help: "How many rounds a ticket gets. It counts from the next round on.", kind: "number", default: 3, value: 3, min: 1, max: 5, unit: "rounds", choices: [], changed: null },
  { key: "ci_grace_minutes", label: "CI grace", help: "How long a commit with no check waits.", kind: "number", default: 10, value: 10, min: 1, max: 120, unit: "minutes", choices: [], changed: null },
  team("team_model", "Team model"),
  team("team_effort", "Team effort"),
  team("team_subagent_model", "Team subagent model"),
  onOff("sccache", "Rust build cache", "on", { at: ago(5), agent: null }),
  onOff("auto_publish", "Publish new issues to GitHub", "on", { at: ago(12), agent: null }),
  choice("comment_approval", "Comments going to GitHub", "ask", [["ask", "Ask for every comment", "Every comment waits for your approval."], ["own", "Auto-approve my own comments", "Yours go straight."], ["all", "Auto-approve everything", "All go straight."]]),
  { ...choice("merge_method", "Merge method", "squash", [["squash", "Squash and merge", "The PR's commits become one commit."], ["merge", "Create a merge commit", "Through a merge commit."], ["rebase", "Rebase and merge", "Replayed one by one."]]), kind: "merge_method" },
  onOff("design_md", "DESIGN.md", "on", { at: ago(2 / 24), agent: { id: "a1", name: "Loft Designer" } }),
];

let saved: [string, string, unknown][] = [];

async function render(path: string) {
  const { createRoot } = await import("react-dom/client");
  const { api } = await vite.ssrLoadModule("/src/lib/api.ts");
  for (const k of Object.keys(api)) api[k] = () => new Promise(() => {});
  let view = { project: "harbor", settings: settings() };
  saved = [];
  api.repos = () => Promise.resolve([{ name: "harbor", github: "octo/harbor" }]);
  api.projectSettings = () => Promise.resolve(view);
  api.setProjectSetting = (project: string, key: string, value: unknown) => {
    saved.push([project, key, value]);
    view = { ...view, settings: view.settings.map((s: any) => (s.key === key ? { ...s, value, changed: { at: new Date().toISOString(), agent: null } } : s)) };
    return Promise.resolve(view);
  };
  api.projectBranches = () => Promise.resolve({ repo: "octo/harbor", default_branch: "main", branches: ["main", "next"] });
  api.projectMergeMethods = () => Promise.resolve({ repo: "octo/harbor", allowed: ["squash", "merge", "rebase"], method: "squash" });
  api.projectActions = () => Promise.resolve({ project: "harbor", repo: null, why: "Not on GitHub." });
  const { MemoryRouter, Routes, Route, useLocation } = await vite.ssrLoadModule("/test/withRouter.ts");
  const { default: ProjectSettingsPage, OldProjectSettings } = await vite.ssrLoadModule("/src/pages/ProjectSettings.tsx");
  const Where = () => h("output", { id: "where" }, useLocation().pathname);
  const div = document.body.appendChild(document.createElement("div"));
  await act(async () =>
    createRoot(div).render(
      h(MemoryRouter, { initialEntries: [path] },
        h(Where),
        h(Routes, null,
          h(Route, { path: "/projects/:name/settings", element: h(OldProjectSettings) }),
          h(Route, { path: "/projects/:name/settings/:page", element: h(ProjectSettingsPage) }))),
    ),
  );
  await act(async () => new Promise((r) => setTimeout(r, 20)));
  return div;
}

const where = (div: HTMLElement) => div.querySelector("#where")!.textContent;
/** Each row's name and its "default or set by" line, in page order. */
const rows = (div: HTMLElement) =>
  [...div.querySelectorAll(".panel .divide-y > div")].filter((r) => r.querySelector("p.font-mono")).map((r) => [r.querySelector("span.text-fg")!.textContent, r.querySelector("p.font-mono")!.textContent]);

test("the old Project settings link and an unknown page open Delivery", async () => {
  assert.equal(where(await render("/projects/harbor/settings")), "/projects/harbor/settings/delivery");
  assert.equal(where(await render("/projects/harbor/settings/nope")), "/projects/harbor/settings/delivery");
});

test("each page has the header, the left list with it lit, and only its own settings, each saying who set it", async () => {
  const div = await render("/projects/harbor/settings/delivery");
  assert.equal(div.querySelector("h1")!.textContent, "Project settingsocto/harbor", "the title, the repo slug as its count");
  assert.equal(div.querySelector('header a[href="/projects/harbor"]')!.textContent?.trim(), "harbor", "the back link to the project");
  const nav = [...div.querySelectorAll('nav[aria-label="Project settings"] a')].map((a) => [a.textContent, a.getAttribute("href"), a.getAttribute("aria-current")]);
  assert.deepEqual(nav, [
    ["Delivery", "/projects/harbor/settings/delivery", "page"],
    ["Reviewers & team", "/projects/harbor/settings/team", null],
    ["GitHub", "/projects/harbor/settings/github", null],
    ["Build & design", "/projects/harbor/settings/build", null],
  ]);
  assert.deepEqual(rows(div), [["Base branch", "Loft's default"], ["CI mode", "Loft's default"], ["CI grace", "Loft's default"], ["Rounds of changes", "Loft's default"], ["Merge method", "Loft's default"]]);

  assert.deepEqual(rows(await render("/projects/harbor/settings/github")), [["Publish new issues to GitHub", "Set by you 12d ago"], ["Comments going to GitHub", "Loft's default"]]);
  assert.deepEqual(rows(await render("/projects/harbor/settings/build")), [["Rust build cache", "Set by you 5d ago"], ["DESIGN.md", "Set by Loft Designer 2h ago"]]);
  assert.deepEqual(rows(await render("/projects/harbor/settings/team")), [["Model", "Loft's default"], ["Effort", "Loft's default"], ["Subagent model", "Loft's default"]]);
});

test("a row's line is its current choice, with the long explanation behind (?)", async () => {
  const div = await render("/projects/harbor/settings/delivery");
  const ci = [...div.querySelectorAll(".panel .divide-y > div")].find((r) => r.textContent?.startsWith("CI mode"))!;
  assert.match(ci.textContent ?? "", /Each ticket closes only once its CI is green\./);
  assert.ok(ci.querySelector('button[aria-label="More about CI mode"]'), "the (?) holds the help");
  const grace = [...div.querySelectorAll(".panel .divide-y > div")].find((r) => r.textContent?.startsWith("CI grace"))!;
  assert.equal(grace.querySelector('button[aria-label^="More about"]'), null, "a one-sentence help has no (?)");
});

test("the GitHub page keeps the read-only Actions minutes; Reviewers & team has the LoftFlow and Apply to the team now", async () => {
  assert.match((await render("/projects/harbor/settings/github")).textContent ?? "", /GitHub Actions[\s\S]*Not on GitHub\./);
  const team = await render("/projects/harbor/settings/team");
  assert.match(team.textContent ?? "", /Team model/);
  assert.ok([...team.querySelectorAll("button")].some((b) => b.textContent === "Apply to the team now"));
});

test("the controls save the setting as before, and the row then says you set it", async () => {
  const div = await render("/projects/harbor/settings/delivery");
  const five = [...div.querySelectorAll('[role="group"][aria-label="Rounds of changes"] button')].find((b) => b.textContent === "5") as HTMLButtonElement;
  await act(async () => five.click());
  await act(async () => new Promise((r) => setTimeout(r, 10)));
  assert.deepEqual(saved, [["harbor", "max_rounds", 5]]);
  assert.equal(five.getAttribute("aria-pressed"), "true");
  assert.deepEqual(rows(div)[3], ["Rounds of changes", "Set by you just now"]);

  const build = await render("/projects/harbor/settings/build");
  await act(async () => (build.querySelector('[role="switch"][aria-label="Rust build cache"]') as HTMLButtonElement).click());
  await act(async () => new Promise((r) => setTimeout(r, 10)));
  assert.deepEqual(saved, [["harbor", "sccache", "off"]]);
  assert.match(build.textContent ?? "", /Rust build cache is off\./, "the line follows the choice");

  const github = await render("/projects/harbor/settings/github");
  const select = github.querySelector('select[aria-label="Comments going to GitHub"]') as HTMLSelectElement;
  select.value = "all";
  await act(async () => select.dispatchEvent(new dom.window.Event("change", { bubbles: true })));
  await act(async () => new Promise((r) => setTimeout(r, 10)));
  assert.deepEqual(saved, [["harbor", "comment_approval", "all"]]);
});

test("another page of the list opens at its top", async () => {
  const div = await render("/projects/harbor/settings/delivery");
  const scroller = div.querySelector<HTMLElement>(".overflow-y-auto")!;
  // jsdom has no layout, so `scrollTop` is always 0: a writable one stands in for the browser's.
  Object.defineProperty(scroller, "scrollTop", { value: 400, writable: true, configurable: true });
  await act(async () => div.querySelector<HTMLElement>('nav[aria-label="Project settings"] a[href="/projects/harbor/settings/github"]')!.click());
  await act(async () => new Promise((r) => setTimeout(r, 20)));
  assert.equal(where(div), "/projects/harbor/settings/github");
  assert.equal(scroller.scrollTop, 0);
});
