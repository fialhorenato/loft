// The Project page before the projects folder is read (#936): the whole page is a skeleton that tells a screen reader
// it's loading, as the #926 dialogs do, until the Overview shows. Its own file: the projects list is read once per
// process and kept, so it must be the first read. In jsdom with `api` stubbed.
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
  name: "harbor", path: "~/projects/harbor", branch: "main", remote: null, github: null, ahead: 0, behind: 0, staged: 0, modified: 0, untracked: 0,
  stashes: 0, branches: 1, total_commits: 1, last_commit: null, daily: [], languages: [], contributors: [], sites: [], error: null,
};

test("the whole page is a busy skeleton until the projects are read, then the Overview", async () => {
  const { createRoot } = await import("react-dom/client");
  const { api } = await vite.ssrLoadModule("/src/lib/api.ts");
  for (const k of Object.keys(api)) api[k] = () => new Promise(() => {});
  let answer!: (v: unknown) => void;
  api.repos = () => new Promise((r) => (answer = r));
  const { MemoryRouter, Routes, Route } = await vite.ssrLoadModule("/test/withRouter.ts");
  const { default: ProjectPage } = await vite.ssrLoadModule("/src/pages/ProjectPage.tsx");
  const div = document.body.appendChild(document.createElement("div"));
  await act(async () => createRoot(div).render(h(MemoryRouter, { initialEntries: ["/projects/harbor"] }, h(Routes, null, h(Route, { path: "/projects/:name", element: h(ProjectPage) })))));
  await act(async () => new Promise((r) => setTimeout(r, 20)));

  assert.ok(div.querySelector('[aria-busy="true"][aria-label="Loading the project"] .skeleton'), "a busy skeleton while the projects are read");
  await act(async () => answer([repo]));
  await act(async () => new Promise((r) => setTimeout(r, 20)));
  assert.equal(div.querySelectorAll('[aria-label="Loading the project"]').length, 0, "gone once they're read");
  assert.match(div.textContent ?? "", /Recent commits/);
});
