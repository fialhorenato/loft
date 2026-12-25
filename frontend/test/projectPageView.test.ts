// The Project page in jsdom, with `api` stubbed: the Overview shows what the repo drawer did, a panel that fails says so
// with Try again while the others keep working, and the header's Settings button opens the Project settings.
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { JSDOM } from "jsdom";
import { createServer, type ViteDevServer } from "vite";
import { act, createElement as h } from "react";

const dom = new JSDOM("<!doctype html><body></body>", { url: "http://localhost/projects/harbor", pretendToBeVisual: true });
Object.assign(globalThis, { window: dom.window, document: dom.window.document, IS_REACT_ACT_ENVIRONMENT: true });
for (const k of ["HTMLElement", "Node", "Event", "requestAnimationFrame", "cancelAnimationFrame"]) Object.assign(globalThis, { [k]: (dom.window as any)[k] });
Object.assign(globalThis, { EventSource: class { addEventListener() {} removeEventListener() {} close() {} } });

let vite: ViteDevServer;
before(async () => {
  vite = await createServer({ logLevel: "silent", appType: "custom", server: { middlewareMode: true, hmr: false } });
});
after(() => vite.close());

const repo = {
  name: "harbor", path: "~/projects/harbor", branch: "main", remote: "git@github.com:octo/harbor.git", github: "octo/harbor",
  ahead: 2, behind: 0, staged: 0, modified: 1, untracked: 0, stashes: 0, branches: 3, total_commits: 400, last_commit: null,
  daily: Array(182).fill(1), languages: [["TypeScript", 71], ["Swift", 18]], contributors: [],
  sites: [{ name: "harbor-preview", url: "http://box:20261", description: null, group: null, private: false }], error: null,
};

async function render(path: string, stub: (api: any) => void) {
  const { createRoot } = await import("react-dom/client");
  const { api } = await vite.ssrLoadModule("/src/lib/api.ts");
  for (const k of Object.keys(api)) api[k] = () => Promise.resolve(null);
  api.repos = () => Promise.resolve([repo]);
  api.tasks = () => Promise.resolve([]);
  api.deliverySummaries = () => Promise.resolve([]);
  api.github = () => Promise.resolve({ harbor: { slug: "octo/harbor", stars: 1, forks: 0, watchers: 0, default_branch: "main", description: "A small chat app with voice notes.", error: null,
    pulls: [{ number: 212, title: "Voice notes in chat", author: "dev-agent", url: "https://github.com/octo/harbor/pull/212", draft: false, labels: [], comments: 0, created_at: "", updated_at: new Date().toISOString() }], issues: [] } });
  api.projectActions = () => Promise.resolve({ project: "harbor", repo: null, why: "Not on GitHub." });
  stub(api);
  const { MemoryRouter, Routes, Route } = await vite.ssrLoadModule("/test/withRouter.ts");
  const { default: ProjectPage } = await vite.ssrLoadModule("/src/pages/ProjectPage.tsx");
  const div = document.body.appendChild(document.createElement("div"));
  await act(async () =>
    createRoot(div).render(
      h(MemoryRouter, { initialEntries: [path] }, h(Routes, null, h(Route, { path: "/projects/:name", element: h(ProjectPage) }))),
    ),
  );
  await act(async () => new Promise((r) => setTimeout(r, 20)));
  return div;
}

test("the Overview shows the project's details, and a failed panel offers Try again while the others work", async () => {
  let fail = true;
  const div = await render("/projects/harbor", (api) => {
    api.activity = () =>
      fail
        ? Promise.reject(new Error("git log failed"))
        : Promise.resolve({ commits: [{ hash: "a1c9f2e00", subject: "Record button states", author: "Rosa", login: "rosa-lima", timestamp: Date.now() / 1000 - 2400, insertions: null, deletions: null }],
            contributors: [{ name: "Rosa", login: "rosa-lima", commits: 96, last: Date.now() / 1000 - 2400, daily: Array(182).fill(0) }] });
  });
  const text = () => div.textContent ?? "";
  for (const s of ["harbor", "A small chat app with voice notes.", "Open on GitHub", "Settings", "main", "~1 modified", "harbor-preview", "Pull requests · 1", "Voice notes in chat", "TypeScript", "No Delivery is running.", "Not on GitHub."]) {
    assert.ok(text().includes(s), `shows ${s}`);
  }
  assert.match(text(), /Couldn't read the commits: git log failed/);
  assert.equal(div.querySelectorAll('[aria-label="Loading the commits"]').length, 0, "not busy once they fail");
  assert.match(text(), /Couldn't read the contributors: git log failed/);
  const retry = [...div.querySelectorAll("button")].find((b) => b.textContent === "Try again")!;
  assert.ok(retry, "Try again");
  fail = false;
  await act(async () => retry.click());
  await act(async () => new Promise((r) => setTimeout(r, 20)));
  assert.doesNotMatch(text(), /Couldn't read/);
  assert.match(text(), /Record button states/);
  assert.match(text(), /rosa-lima · a1c9f2e/);
});

test("Recent commits shows a skeleton while the commits load, then the commits", async () => {
  let answer!: (v: unknown) => void;
  const div = await render("/projects/harbor", (api) => {
    api.activity = () => new Promise((r) => (answer = r));
  });
  // #936: the skeleton tells a screen reader the list is loading, as the #926 dialogs do.
  assert.ok(div.querySelector('[aria-busy="true"][aria-label="Loading the commits"] .skeleton'), "a busy skeleton while the commits load");
  await act(async () => answer({ commits: [{ hash: "b2d0e1f00", subject: "Ship the waveform", author: "Rosa", login: "rosa-lima", timestamp: Date.now() / 1000 - 60, insertions: null, deletions: null }], contributors: [] }));
  await act(async () => new Promise((r) => setTimeout(r, 20)));
  assert.equal(div.querySelectorAll('[aria-label="Loading the commits"], [aria-busy="true"]').length, 0, "not busy once they load");
  assert.match(div.textContent ?? "", /Ship the waveform/);
});

test("the header shows Settings, then Open on GitHub, and no Overview / Settings switch", async () => {
  const div = await render("/projects/harbor", () => {});
  const actions = [...div.querySelectorAll("header a")].map((a) => [a.textContent?.trim(), a.getAttribute("href")]);
  assert.deepEqual(actions, [["Settings", "/projects/harbor/settings/delivery"], ["Open on GitHub", "https://github.com/octo/harbor"]]);
  assert.equal(div.querySelector('nav[aria-label="Project page"]'), null, "no Overview / Settings switch");
  assert.doesNotMatch(div.textContent ?? "", /Overview/);
});
