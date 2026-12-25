// The Stats tab's "This week so far" tiles when GitHub can't be read (#597), in jsdom against a fake API.
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { JSDOM } from "jsdom";
import { createServer, type ViteDevServer } from "vite";
import { act, createElement as h, type ReactNode } from "react";

const dom = new JSDOM("<!doctype html><body></body>", { url: "http://localhost/", pretendToBeVisual: true });
Object.assign(globalThis, { window: dom.window, document: dom.window.document, IS_REACT_ACT_ENVIRONMENT: true });
for (const k of ["HTMLElement", "Node", "Event", "MouseEvent"]) Object.assign(globalThis, { [k]: (dom.window as any)[k] });
// Reduced motion: the values show at once.
Object.assign(dom.window, { matchMedia: () => ({ matches: true, addEventListener() {}, removeEventListener() {} }) });
Object.assign(globalThis, { ResizeObserver: class { observe() {} disconnect() {} } });

let stats: object = {};
globalThis.fetch = (async (url: string) => new Response(JSON.stringify(url.endsWith("/stats/weeks") ? stats : {}), { status: 200 })) as typeof fetch;

let vite: ViteDevServer;
let Stats: () => ReactNode;
let createRoot: typeof import("react-dom/client").createRoot;
before(async () => {
  ({ createRoot } = await import("react-dom/client"));
  vite = await createServer({ logLevel: "silent", appType: "custom", server: { middlewareMode: true, hmr: false } });
  ({ Stats } = await vite.ssrLoadModule("/src/pages/home/Stats.tsx"));
});
after(() => vite.close());

const series = (last: number, previous: number) => ({ weeks: [...Array(11).fill(1), last], previous, by: {} });
const week = (github_repos: number, github_errors: string[]) => ({
  now: new Date().toISOString(), weeks: Array(12).fill(new Date().toISOString()), previous_until: "", agents: [], daily: { days: [], by: {} },
  commits: series(128, 97), prs_merged: series(14, 11), tickets_closed: series(19, 22), runs: series(342, 288), cost_usd: series(61.2, 48),
  github_repos, github_errors,
});

/** Each tile's text: label, value, sub-line. */
async function tiles() {
  const div = document.body.appendChild(document.createElement("div"));
  const root = createRoot(div);
  act(() => root.render(h(Stats as any)));
  await act(() => new Promise((r) => setTimeout(r, 50)));
  const out = [...div.querySelectorAll(".bg-ink-850")].map((t) => [...t.children].slice(0, 3).map((c) => c.textContent));
  act(() => root.unmount());
  return out;
}

test("every GitHub repo read: PRs and tickets show their numbers", async () => {
  stats = week(2, []);
  const t = await tiles();
  assert.deepEqual(t[1], ["PRs merged", "14", "11 last week"]);
  assert.deepEqual(t[2], ["Tickets closed", "19", "22 last week"]);
});

test("no GitHub repo read: PRs and tickets say their numbers are missing, not zero", async () => {
  stats = { ...week(1, ["octo/app: GitHub answered 403"]), prs_merged: series(0, 0), tickets_closed: series(0, 0) };
  const t = await tiles();
  assert.deepEqual(t[1], ["PRs merged", "—", "Couldn't read GitHub"]);
  assert.deepEqual(t[2], ["Tickets closed", "—", "Couldn't read GitHub"]);
  assert.deepEqual(t[0], ["Commits", "128", "97 last week"], "the other tiles stay");
});

test("some GitHub repos read: PRs and tickets say their numbers are incomplete", async () => {
  stats = week(3, ["octo/gone: GitHub answered 404"]);
  const t = await tiles();
  assert.deepEqual(t[1], ["PRs merged", "14", "11 last week · incomplete: octo/gone: GitHub answered 404"]);
  assert.deepEqual(t[2], ["Tickets closed", "19", "22 last week · incomplete: octo/gone: GitHub answered 404"]);
  assert.deepEqual(t[3], ["Agent runs", "342", "288 last week"]);
});

test("charts with no numbers say so, each on its own line (#598)", async () => {
  stats = week(1, []);
  const div = document.body.appendChild(document.createElement("div"));
  const root = createRoot(div);
  act(() => root.render(h(Stats as any)));
  await act(() => new Promise((r) => setTimeout(r, 50)));
  const text = div.textContent ?? "";
  for (const line of ["No commits this week.", "No commits in the last 9 weeks.", "No commits in the last 7 days.", "No agent runs in the last 9 weeks."]) {
    assert.ok(text.includes(line), line);
  }
  act(() => root.unmount());
});
