// Renders the chat's merge-order card in jsdom. Vite loads the component, so the .tsx compiles as it does in the app.
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { JSDOM } from "jsdom";
import { createServer, type ViteDevServer } from "vite";
import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import type { PullRequest } from "../src/lib/api.ts";

const dom = new JSDOM("<!doctype html><body></body>", { pretendToBeVisual: true });
Object.assign(globalThis, { window: dom.window, document: dom.window.document, IS_REACT_ACT_ENVIRONMENT: true });
for (const k of ["HTMLElement", "Node", "Event", "MouseEvent"]) Object.assign(globalThis, { [k]: (dom.window as any)[k] });

let vite: ViteDevServer;
let TaggedPrs: (p: { prs: PullRequest[]; project: string }) => unknown;
before(async () => {
  vite = await createServer({ logLevel: "silent", appType: "custom", server: { middlewareMode: true, hmr: false } });
  ({ TaggedPrs } = await vite.ssrLoadModule("/src/pages/agents/TaggedPrs.tsx"));
});
after(() => vite.close());

// Checked just now, so no row asks the server to catch up.
const pr = (number: number, more: Partial<PullRequest> = {}): PullRequest =>
  ({
    id: `p${number}`, agent_id: "a", slug: "octo/loft", number, title: `Title ${number}`, url: `https://github.com/octo/loft/pull/${number}`,
    state: "open", draft: false, mergeable: true, mergeable_state: "clean", head_ref: `b${number}`, base_ref: "main",
    checked_at: new Date().toISOString(), checks: null, labels: [], merge_method: "squash", merge_methods: ["squash"],
    additions: 5, deletions: 2, changed_files: 1, commits: 1, comments: 0, behind_by: 0, merged_by: null, merged_at: null, closed_at: null, error: null,
    ...more,
  }) as PullRequest;

function render(prs: PullRequest[]) {
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  act(() => root.render(createElement(TaggedPrs as any, { prs, project: "loft" })));
  return { host, done: () => act(() => root.unmount()) };
}

const toggles = (host: Element) => [...host.querySelectorAll("button[aria-expanded]")];
const click = (el: Element) => act(() => void el.dispatchEvent(new dom.window.MouseEvent("click", { bubbles: true })));

test("open rows are numbered in merge order, a stacked one after its base; merged and closed last, unnumbered", () => {
  const { host, done } = render([
    pr(1108, { state: "merged" }), pr(1114, { base_ref: "b1112" }), pr(1112), pr(1102, { state: "closed" }), pr(1116, { draft: true }),
  ]);
  assert.deepEqual(toggles(host).map((b) => b.getAttribute("aria-label")), [
    "Show pull request #1112, 1st to merge",
    "Show pull request #1114, 2nd to merge",
    "Show pull request #1116, 3rd to merge",
    "Show pull request #1108",
    "Show pull request #1102",
  ]);
  assert.deepEqual(toggles(host).map((b) => b.firstElementChild!.textContent), ["1", "2", "3", "", ""]);
  const group = host.querySelector("[role=group]")!;
  assert.equal(document.getElementById(group.getAttribute("aria-labelledby")!)!.textContent, "Merged and closed");
  assert.deepEqual([...group.querySelectorAll("button[aria-expanded]")].map((b) => b.getAttribute("aria-label")), ["Show pull request #1108", "Show pull request #1102"]);
  done();
});

test("no divider when nothing is open", () => {
  const { host, done } = render([pr(1, { state: "merged" }), pr(2, { state: "closed" })]);
  assert.equal(host.querySelector("[role=group]"), null);
  assert.doesNotMatch(host.textContent!, /Merged and closed/);
  done();
});

test("a row says what holds it without being opened; a ready row says nothing", () => {
  const { host, done } = render([pr(1), pr(2, { mergeable: false, mergeable_state: "dirty" }), pr(3, { base_ref: "b1" })]);
  const merge = (n: number) => host.querySelector(`[aria-label="Merge #${n}"]`) as HTMLButtonElement;
  assert.match(host.textContent!, /Has merge conflicts/);
  assert.match(host.textContent!, /After #1/);
  assert.doesNotMatch(host.textContent!, /Ready to merge/);
  assert.equal(merge(1).disabled, false);
  assert.equal(merge(2).disabled, true);
  assert.equal(merge(2).title, "Has merge conflicts");
  assert.equal(merge(3).title, "After #1");
  done();
});

test("an opened row adds its details, not a second card", () => {
  const { host, done } = render([pr(1112, { head_ref: "fix/pill" }), pr(1108, { state: "merged", merged_by: "octo", merged_at: new Date().toISOString() })]);
  for (const b of toggles(host)) click(b);
  const text = host.textContent!;
  assert.match(text, /fix\/pill/);
  assert.match(text, /No conflicts with main\. Squash and merge is this project's merge method\./);
  assert.match(text, /Merged by octo · /);
  assert.equal(host.querySelectorAll('a[href="https://github.com/octo/loft/pull/1112"]').length, 1, "Open on GitHub, once");
  assert.equal(host.querySelectorAll("button[aria-label^=Merge]").length, 1, "one Merge, on the open row");
  assert.equal(host.querySelector('[aria-label="Refresh pull request status"]'), null, "no nested card");
  assert.equal(text.split("Title 1112").length - 1, 1, "the title once");
  assert.equal(text.split("Merged by").length - 1, 1, "Merged by, once");
  assert.ok(![...host.querySelectorAll("button")].some((b) => b.textContent!.trim() === "Merged"), "no Merged button");
  done();
});

test("a stacked row says it waits for its base alongside whatever else holds it", () => {
  const { host, done } = render([pr(1), pr(2, { base_ref: "b1", draft: true }), pr(3, { base_ref: "b2", mergeable: false, mergeable_state: "dirty" })]);
  const line2 = (n: number) => host.querySelector(`[aria-label="Merge #${n}"]`)!.parentElement!.textContent!;
  assert.match(line2(2), /After #1.*Draft/);
  assert.match(line2(3), /After #2.*Has merge conflicts/);
  done();
});

test("only the merge-order detail lets a long branch name wrap; the single card keeps its chips whole", () => {
  const long = pr(1, { head_ref: "feat/a-very-long-branch-name-that-runs-past-a-phone" });
  const one = render([long]);
  assert.ok(![...one.host.querySelectorAll("span")].some((s) => s.className.includes("overflow-wrap")));
  one.done();
  const many = render([long, pr(2)]);
  click(toggles(many.host)[0]);
  assert.ok([...many.host.querySelectorAll("span")].some((s) => s.className.includes("overflow-wrap") && s.textContent === long.head_ref));
  many.done();
});
