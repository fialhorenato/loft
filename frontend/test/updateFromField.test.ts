// Update from in jsdom: the Settings draft drives the field, so Discard (the draft back to what's saved) clears it
// and its warning, and an empty setting shows the branch Loft follows only as a placeholder.
import { after, afterEach, before, test } from "node:test";
import assert from "node:assert/strict";
import { JSDOM } from "jsdom";
import { createServer, type ViteDevServer } from "vite";
import { act, createElement as h, type ReactNode } from "react";

const dom = new JSDOM("<!doctype html><body></body>", { url: "http://localhost/", pretendToBeVisual: true });
Object.assign(globalThis, { window: dom.window, document: dom.window.document, IS_REACT_ACT_ENVIRONMENT: true });
for (const k of ["HTMLElement", "Node", "Event", "KeyboardEvent"]) Object.assign(globalThis, { [k]: (dom.window as any)[k] });

let vite: ViteDevServer;
let UpdateFromView: (p: object) => ReactNode;
let OlderBuildNotice: (p: object) => ReactNode;
let createRoot: typeof import("react-dom/client").createRoot;
before(async () => {
  ({ createRoot } = await import("react-dom/client"));
  vite = await createServer({ logLevel: "silent", appType: "custom", server: { middlewareMode: true, hmr: false } });
  ({ UpdateFromView, OlderBuildNotice } = await vite.ssrLoadModule("/src/pages/UpdateFrom.tsx"));
});
const mounted: (() => void)[] = [];
afterEach(() => mounted.splice(0).forEach((u) => u()));
after(() => vite.close());

const status = (branch: string | null) => ({ phase: "up_to_date", current: "abc1234", branch, latest: null, running_agents: 0, error: null, why: null });
function mount(p: object) {
  const root = createRoot(document.body.appendChild(document.createElement("div")));
  const render = (q: object) => act(() => root.render(h(UpdateFromView, { saved: "", status: status("main"), live: true, onChange: () => {}, ...q })));
  render(p);
  mounted.push(() => act(() => root.unmount()));
  return render;
}
const input = () => document.querySelector("input") as HTMLInputElement;
const alert = () => document.querySelector('[role="alert"]');

test("an empty setting shows the followed branch as a placeholder, and no warning", () => {
  mount({ value: "" });
  assert.equal(input().value, "");
  assert.equal(input().placeholder, "main");
  assert.equal(alert(), null);
});

test("a detached checkout has no placeholder", () => {
  mount({ value: "", status: status(null) });
  assert.equal(input().placeholder, "");
});

test("a typed branch warns; the draft back to the saved one (Discard) clears the field and the warning", () => {
  const render = mount({ value: "develop" });
  assert.equal(input().value, "develop");
  assert.match(alert()?.textContent ?? "", /^Saving switches Loft to this branch/);
  render({ value: "" });
  assert.equal(input().value, "");
  assert.equal(alert(), null);
});

test("the saved branch is followed: the field shows it with no warning", () => {
  mount({ value: "develop", saved: "develop", status: status("develop") });
  assert.equal(input().placeholder, "develop");
  assert.equal(alert(), null);
});

test("a failed build's error keeps its lines", () => {
  const error = "`cargo build` failed: error[E0425]: cannot find value `relay_key`\n  --> src/push.rs:12:5\n   |\n12 |     relay_key";
  mount({ value: "", status: { ...status("develop"), phase: "error", error } });
  const why = document.querySelector("[data-why]") as HTMLElement;
  assert.equal(why.textContent, error);
  assert.match(why.className, /\bwhitespace-pre-wrap\b/);
});

test("while an update builds, Settings names its step and how long it has been on it; a failed step names itself (#1043)", () => {
  const since = new Date(Date.now() - 125_000).toISOString();
  const render = mount({ value: "", status: { ...status("develop"), phase: "updating", latest: "def5678", step: "Pulling develop", step_since: since } });
  const step = document.querySelector("[data-step]") as HTMLElement;
  assert.match(step.textContent!, /^Pulling develop · 2m 5s$/);
  assert.equal(step.querySelector("[aria-hidden=true]")!.textContent, " · 2m 5s", "the ticking time is hidden from the live region");
  // With the event stream down the step may be stale: no ticking time, as in the bar.
  render({ value: "", live: false, status: { ...status("develop"), phase: "updating", latest: "def5678", step: "Pulling develop", step_since: since } });
  assert.equal(document.querySelector("[data-step]")!.textContent, "Pulling develop");
  const error = "Building web failed: `pnpm run build` failed: error TS2304";
  render({ value: "", status: { ...status("develop"), phase: "error", error } });
  assert.equal(document.querySelector("[data-step]"), null);
  assert.equal(document.querySelector("[data-why]")!.textContent, error);
});

test("an update waiting for a click shows its commit's subject and 'Update to <sha>' beside Update from (#1038)", async () => {
  const { api } = await vite.ssrLoadModule("/src/lib/api.ts");
  const sent: string[] = [];
  api.installUpdate = async (sha: string) => (sent.push(sha), { ok: true });
  const available = { ...status("develop"), phase: "available", latest: "def5678", latest_sha: "def5678a9b0c1d2e3f4a5b6c7d8e9f0a1b2c3d4e", subject: "Add the Update click" };
  const render = mount({ value: "", saved: "develop", status: available });
  const row = document.querySelector("[data-update-to]")!;
  assert.equal(row.textContent, "Add the Update clickUpdate to def5678");
  assert.match(document.querySelector('[role="status"]')!.textContent!, /^update available/);
  await act(async () => void (row.querySelector("button") as HTMLButtonElement).click());
  assert.deepEqual(sent, [available.latest_sha]);
  // No button without the full sha (an older server): the server would refuse any other (#1059).
  render({ value: "", saved: "develop", status: { ...available, latest_sha: null } });
  assert.equal(document.querySelector("[data-update-to] button"), null);
  // Gone once it waits for agents: the click was given.
  render({ value: "", saved: "develop", status: { ...status("develop"), phase: "waiting", latest: "def5678" } });
  assert.equal(document.querySelector("[data-update-to]"), null);
});

test("'Update to <sha>' sends the full sha and shows it as its tooltip (#1052)", async () => {
  const { api } = await vite.ssrLoadModule("/src/lib/api.ts");
  const sent: string[] = [];
  api.installUpdate = async (sha: string) => (sent.push(sha), { ok: true });
  const full = "def5678a9b0c1d2e3f4a5b6c7d8e9f0a1b2c3d4e";
  mount({ value: "develop", saved: "develop", status: { ...status("develop"), phase: "available", latest: "def5678", latest_sha: full, subject: "x" } });
  const button = document.querySelector("[data-update-to] button") as HTMLButtonElement;
  assert.equal(button.textContent, "Update to def5678");
  assert.equal(button.title, `${full}\nx`, "the full sha and the subject");
  await act(async () => void button.click());
  assert.deepEqual(sent, [full]);
});

test("in Settings 'Update to <sha>' is a 44-point secondary button, and a refusal shows under it (#1052)", async () => {
  const { api } = await vite.ssrLoadModule("/src/lib/api.ts");
  api.installUpdate = async () => {
    throw new Error("That isn't the update Loft offers.");
  };
  mount({ value: "develop", saved: "develop", status: { ...status("develop"), phase: "available", latest: "def5678", latest_sha: "def5678a9b0c1d2e3f4a5b6c7d8e9f0a1b2c3d4e", subject: "x" } });
  const row = document.querySelector("[data-update-to]")!;
  assert.match(row.className, /items-center/);
  const button = row.querySelector("button") as HTMLButtonElement;
  assert.deepEqual([button.classList.contains("btn"), button.classList.contains("hit-44")], [true, true]);
  assert.equal(button.querySelector(".font-mono")!.textContent, "def5678", "the sha in mono");
  // One child: the button's flex gap doesn't add to the space before the sha (#1059).
  assert.deepEqual([button.childNodes.length, button.firstElementChild!.textContent], [1, "Update to def5678"]);
  await act(async () => void button.click());
  assert.equal(row.querySelector("[role=alert]")?.textContent, "That isn't the update Loft offers.");
});

test("an empty Update from on a branch that asks says Loft stays there, naming origin's default branch (#1059)", () => {
  const stays = () => document.querySelector("[data-stays]")?.textContent ?? null;
  const asking = { ...status("develop"), asks: true, default_branch: "main" };
  const render = mount({ value: "", saved: "develop", status: asking });
  assert.equal(stays(), "Loft stays on develop: pick main to go back. Each new commit on develop waits for your click.");
  render({ value: "main", saved: "develop", status: asking });
  assert.equal(stays(), null, "not once a branch is typed");
  // The server says whether the branch asks: main asks on a repo whose default is master, and master doesn't.
  render({ value: "", saved: "", status: { ...status("main"), asks: true, default_branch: "master" } });
  assert.equal(stays(), "Loft stays on main: pick master to go back. Each new commit on main waits for your click.");
  render({ value: "", saved: "", status: { ...status("master"), asks: false, default_branch: "master" } });
  assert.equal(stays(), null, "not on the default branch");
  render({ value: "", saved: "", status: status("develop") });
  assert.equal(stays(), null, "not when an older server doesn't say");
});

test("the older-build notice says why, which builds, the first error lines and the fix", () => {
  const root = createRoot(document.body.appendChild(document.createElement("div")));
  mounted.push(() => act(() => root.unmount()));
  const error = "error: failed to run custom build command for `whisper-rs-sys v0.14.1`\nCaused by:\n  is `cmake` not installed?";
  const fix = "Voice needs CMake and LLVM to build: run ./setup.sh to check, then start Loft again with ./start.sh.";
  act(() => root.render(h(OlderBuildNotice, { build: { running: "abc1234", head: "def5678", error, fix, since: "2026-12-09T08:00:00Z" } })));
  const notice = alert() as HTMLElement;
  assert.match(notice.textContent ?? "", /^Loft is running an older build: the last build failed/);
  assert.match(notice.textContent ?? "", /It runs abc1234; the checkout is at def5678\./);
  assert.equal(notice.querySelector("[data-error]")?.textContent, error);
  assert.ok(notice.textContent?.endsWith(fix));
});
