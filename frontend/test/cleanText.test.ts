// Run with `pnpm test` (Node's own test runner; Node strips the types).
import { test } from "node:test";
import assert from "node:assert/strict";
import { afterSafeCheck, anywayFiles, cleanProgress, statusTone, unticksAfter, chosenRows, tickable, canCheck, cleanState, filterClean, inBatches, initialTicks, selectable, unlockToCheck, cleanLineText, cleanNow, followLog, gitCheckText, oneLine, sizesAge, userClean, withSizes } from "../src/lib/clean.ts";

const item = (o: Partial<{ label: string; blocked: string; opens: boolean; ticked: boolean; to_check: boolean; path: string; doubt: boolean; ignored: string[] }> = {}) => ({
  agent: "a", path: "/s/a/loft", rel: "loft", name: "loft", kind: "clone" as const, bytes: 1, changed: "", command: "rm -rf /s/a/loft",
  label: "", note: "", warning: "", ticked: false, blocked: "", opens: false, doubt: false, ignored: [] as string[], ...o,
});

test("log lines read past tense, like their header", () => {
  const line = { agent: "a", path: "/s/a/old", rel: "old", bytes: 2_200_000_000, error: null, command: "rm -rf /s/a/old" };
  assert.equal(cleanLineText(line), "Removed /s/a/old (2.2 GB)");
  assert.equal(cleanLineText({ ...line, error: "Permission denied" }), "failed /s/a/old: Permission denied");
});

test("Simulator device and process lines say what was done to which one", () => {
  const line = { agent: "a", path: "/sim/U", rel: "Loft Dev 93543007", bytes: 2_000_000_000, error: null, command: "xcrun simctl delete U", done: "Deleted Simulator device" };
  assert.equal(cleanLineText(line), "Deleted Simulator device Loft Dev 93543007 (2.0 GB)");
  assert.equal(cleanLineText({ ...line, rel: "Loft Dev (Loft)", bytes: 0, done: "Shut down Simulator device" }), "Shut down Simulator device Loft Dev (Loft)");
  assert.equal(cleanLineText({ ...line, bytes: 0, error: "busy" }), "failed: Deleted Simulator device Loft Dev 93543007: busy");
  assert.equal(cleanLineText({ ...line, path: "pid 42", rel: "node vite --port 20070", bytes: 0, command: "kill 42", done: "Stopped process" }), "Stopped process node vite --port 20070");
});

test("a name keeps to its one line in Copy commands", () => {
  assert.equal(oneLine("Deleted agent \nrm -r ~\r\t\u0085x"), "Deleted agent rm -r ~x");
  assert.equal(oneLine("Loft Dev"), "Loft Dev");
});

test("only a clone or worktree at the top of a workspace gets Check", () => {
  assert.equal(canCheck(item(), 0), true);
  assert.equal(canCheck({ ...item(), kind: "worktree" }, 0), true);
  assert.equal(canCheck({ ...item(), kind: "folder" }, 0), false);
  assert.equal(canCheck(item(), 1), false);
});

test("a check reads as its sign and lines", () => {
  assert.equal(gitCheckText({ state: "safe", lines: ["Clean, all pushed: safe to delete", "the agent clones it again on its next ticket"] }), "✅ Clean, all pushed: safe to delete · the agent clones it again on its next ticket");
  assert.equal(gitCheckText({ state: "unsafe", lines: ["2 commits not pushed (main)", "Uncommitted changes (1 file)"] }), "⚠️ 2 commits not pushed (main) · Uncommitted changes (1 file)");
  assert.equal(gitCheckText({ state: "unknown", lines: ["Can't check: unusual git config"] }), "❔ Can't check: unusual git config");
});

test("status says Working, why a row is locked, or Deletable", async () => {
  const { cleanStatus, cleanType } = await import("../src/lib/clean.ts");
  assert.deepEqual(cleanStatus(item({ blocked: "Working" }), 0), { text: "Working", locked: true });
  assert.deepEqual(cleanStatus(item({ blocked: "symlink" }), 0), { text: "Locked: symlink", locked: true });
  assert.deepEqual(cleanStatus(item({ opens: true, note: "Clean, all pushed: safe to delete" }), 0), { text: "Deletable", locked: false }, "a main clone git says is safe");
  assert.deepEqual(cleanStatus(item({ opens: true, blocked: "1 commit not pushed (main)" }), 0), { text: "Locked: 1 commit not pushed (main)", locked: true });
  assert.deepEqual(cleanStatus(item({ label: "main clone of loft", opens: true }), 0), { text: "Kept: main clone of loft", locked: true });
  const doubt = "Can't confirm 1 commit is pushed (detached HEAD) · Couldn't ask GitHub: run gh auth login";
  assert.deepEqual(cleanStatus(item({ blocked: doubt, doubt: true }), 0), { text: `❔ ${doubt}`, locked: true }, "a doubt, not a loss");
  assert.deepEqual(cleanStatus(item({ blocked: `${doubt} · 1 tag not pushed (v1)` }), 0), { text: `Locked: ${doubt} · 1 tag not pushed (v1)`, locked: true }, "with work it is sure of, locked");
  assert.deepEqual(cleanStatus(item(), 0), { text: "Deletable", locked: false });
  assert.equal(cleanType(item()), "git clone");
  assert.equal(cleanType({ ...item(), kind: "build" }), "build output");
  assert.equal(cleanType({ ...item(), kind: "mockups" }), "spec mockups");
  assert.equal(cleanType({ ...item(), kind: "derived" }), "Xcode DerivedData");
  // A spec's mockups, locked while its spec is open.
  assert.deepEqual(cleanStatus({ ...item({ blocked: "spec #40 in progress" }), kind: "mockups" as const, agent: "" }, 0), { text: "Locked: spec #40 in progress", locked: true });
});

test("a row no agent owns, like a spec's mockups, is Loft's", async () => {
  const { cleanOwner } = await import("../src/lib/clean.ts");
  const agents = [{ id: "a1b2c3d4e5", name: "Dev" }];
  assert.equal(cleanOwner(agents, "a1b2c3d4e5"), "Dev");
  assert.equal(cleanOwner(agents, ""), "Loft");
  assert.equal(cleanOwner(undefined, ""), "Loft");
  assert.equal(cleanOwner(agents, "ffffffff99"), "Deleted agent ffffffff");
});

test("the table sorts by size, agent or last change, either way", async () => {
  const { sortClean } = await import("../src/lib/clean.ts");
  const a = { ...item(), agent: "b", name: "x", bytes: 5, changed: "2026-01-02T00:00:00Z" };
  const b = { ...item(), agent: "a", name: "y", bytes: 9, changed: "2026-01-01T00:00:00Z" };
  const c = { ...item(), agent: "a", name: "z", bytes: 1, changed: "2026-01-03T00:00:00Z" };
  const names = (s: "size" | "agent" | "changed", desc: boolean) => sortClean([a, b, c], { by: s, desc }, (id) => id).map((i) => i.name).join("");
  assert.equal(names("size", true), "yxz");
  assert.equal(names("size", false), "zxy");
  assert.equal(names("agent", false), "yzx");
  assert.equal(names("changed", true), "zxy");
});

test("an empty or invalid last change sorts as the oldest, not as NaN", async () => {
  const { sortClean } = await import("../src/lib/clean.ts");
  const at = (name: string, changed: string) => ({ ...item(), name, bytes: 1, changed });
  const rows = [at("a", "2026-01-02T00:00:00Z"), at("b", ""), at("c", "not a date"), at("d", "2026-01-01T00:00:00Z")];
  const names = (desc: boolean) => sortClean(rows, { by: "changed", desc }, (id) => id).map((i) => i.name).join("");
  assert.equal(names(false), "bcda");
  assert.equal(names(true), "adbc");
});

test("a locked reason splits into its lines, and the filters keep one agent, one type, or what can be ticked", async () => {
  const { reasonLines, filterClean } = await import("../src/lib/clean.ts");
  assert.deepEqual(reasonLines("2 commits not pushed (main) · Stashed changes · Uncommitted changes (3 files)"), ["2 commits not pushed (main)", "Stashed changes", "Uncommitted changes (3 files)"]);
  assert.deepEqual(reasonLines(""), []);
  const a = { ...item(), agent: "a", name: "x" };
  const b = { ...item(), agent: "b", name: "y", kind: "build", blocked: "Working" };
  const all = { agent: "", type: "", deletable: false };
  assert.equal(filterClean([a, b], all).length, 2);
  assert.deepEqual(filterClean([a, b], { ...all, agent: "b" }).map((i) => i.name), ["y"]);
  assert.deepEqual(filterClean([a, b], { ...all, type: "build output" }).map((i) => i.name), ["y"]);
  assert.deepEqual(filterClean([a, b], { ...all, deletable: true }).map((i) => i.name), ["x"]);
});

test("the Agent filter's Loft keeps only the rows no agent owns, not every row", async () => {
  const { filterClean, cleanFilterAgent } = await import("../src/lib/clean.ts");
  const mine = { ...item(), agent: "a", name: "x" };
  const loft = { ...item(), agent: "", name: "spec-1", kind: "mockups" };
  const all = { agent: "", type: "", deletable: false };
  assert.notEqual(cleanFilterAgent(""), "");
  assert.equal(cleanFilterAgent("a"), "a");
  assert.deepEqual(filterClean([mine, loft], { ...all, agent: cleanFilterAgent("") }).map((i) => i.name), ["spec-1"]);
  assert.deepEqual(filterClean([mine, loft], { ...all, agent: cleanFilterAgent("a") }).map((i) => i.name), ["x"]);
  assert.equal(filterClean([mine, loft], all).length, 2);
});

test("a clone is Deletable only after a clean check; select all skips unchecked and locked rows", () => {
  const clone = item({});
  const folder = { ...item(), path: "/s/a/out", kind: "build" as const };
  const working = { ...item(), path: "/s/b/x", blocked: "Working" };
  assert.equal(cleanState(clone, 0).text, "Check git first");
  assert.equal(cleanState(clone, 0, null).text, "Checking git…");
  assert.equal(cleanState(clone, 0, { state: "unsafe", lines: ["1 commit not pushed (main)", "Stashed changes"] }).text, "1 commit not pushed (main) · Stashed changes");
  assert.equal(cleanState(clone, 0, { state: "unknown", lines: ["Can't check: x"] }).text, "❔ Can't check: x");
  assert.equal(cleanState(clone, 0, { state: "safe", lines: [] }).text, "Deletable · checked");
  assert.equal(cleanState(folder, 0).text, "Deletable");
  const checks = new Map<string, any>();
  assert.deepEqual(selectable([clone, folder, working], checks).map((i) => i.path), ["/s/a/out"]);
  checks.set(clone.path, { state: "safe", lines: [] });
  checks.set(working.path, { state: "safe", lines: [] });
  assert.deepEqual(selectable([clone, folder, working], checks).map((i) => i.path), ["/s/a/loft", "/s/a/out"]);
  // Only what the filters show is offered.
  const shown = filterClean([clone, folder, { ...folder, path: "/s/z", agent: "z" }], { agent: "a", type: "", deletable: false });
  assert.equal(selectable(shown, checks).length, 2);
});

test("a check that can't confirm reads after ❔ and the clone can't be ticked; one sure of a loss has no sign", () => {
  const clone = item();
  const doubt = { state: "unknown" as const, lines: ["Can't confirm 1 commit is pushed (detached HEAD)", "Couldn't ask GitHub: run gh auth login"] };
  assert.equal(cleanState(clone, 0, doubt).text, "❔ Can't confirm 1 commit is pushed (detached HEAD) · Couldn't ask GitHub: run gh auth login");
  assert.equal(tickable(clone, doubt), false);
  assert.equal(cleanState(clone, 0, { state: "unsafe", lines: ["1 commit not pushed (main)"] }).text, "1 commit not pushed (main)");
});

test("Delete anyway is offered only for a clone kept by nothing but ignored files", () => {
  const files = [".env", ".loft/"];
  const env = item({ blocked: "Ignored files that aren't build output (.env, .loft/)", ignored: files });
  assert.deepEqual(anywayFiles(env, 0), files);
  assert.deepEqual(anywayFiles(item({ blocked: "1 commit not pushed (main) · Ignored files that aren't build output (.env)" }), 0), [], "commits too");
  assert.deepEqual(anywayFiles(item({ blocked: "Can't confirm 1 commit is pushed (main)" }), 0), []);
  assert.deepEqual(anywayFiles(item({ blocked: "Working", ignored: files }), 0), []);
  assert.deepEqual(anywayFiles({ ...env, kind: "folder" as const }, 0), [], "only a clone or worktree");
  assert.deepEqual(anywayFiles(env, 1), []);
  // Its own Check, once it ran, decides.
  assert.deepEqual(anywayFiles(env, 0, null), [], "while it runs");
  assert.deepEqual(anywayFiles(env, 0, { state: "unsafe", lines: [], ignored: [".env"] }), [".env"]);
  assert.deepEqual(anywayFiles(env, 0, { state: "unsafe", lines: ["Stashed changes"] }), []);
  assert.deepEqual(anywayFiles(env, 0, { state: "safe", lines: [] }), []);
  assert.deepEqual(anywayFiles(item(), 0, { state: "unsafe", lines: [], ignored: [".env"] }), [".env"], "found by a row's Check");
});

test("inBatches runs at most `limit` at once and reports progress", async () => {
  let live = 0, peak = 0;
  const seen: number[] = [];
  await inBatches([1, 2, 3, 4, 5, 6, 7], 3, async () => { peak = Math.max(peak, ++live); await new Promise((r) => setTimeout(r, 5)); live--; }, (n) => seen.push(n));
  assert.equal(peak, 3);
  assert.deepEqual(seen, [1, 2, 3, 4, 5, 6, 7]);
});

test("Clean starts with the rows the API ticks, but not clones, locked rows or what the API leaves unticked", () => {
  const out = { ...item(), path: "/s/a/dev.log", kind: "file" as const, ticked: true };
  const open = { ...item(), path: "/s/a/scratch/413", kind: "folder" as const, ticked: false };
  const clone = { ...item(), ticked: true };
  const working = { ...out, path: "/s/b/x.log", blocked: "Working" };
  assert.deepEqual([...initialTicks([out, open, clone, working])], ["/s/a/dev.log"]);
});

test("a clone's checkbox works only after a safe check: not before, while it runs, or when unsafe", () => {
  const clone = item({});
  const folder = { ...item(), path: "/s/a/out", kind: "build" as const };
  assert.equal(tickable(clone, undefined), false);
  assert.equal(tickable(clone, null), false);
  assert.equal(tickable(clone, { state: "unsafe", lines: [] }), false);
  assert.equal(tickable(clone, { state: "unknown", lines: [] }), false);
  assert.equal(tickable(clone, { state: "safe", lines: [] }), true);
  assert.equal(tickable(folder, undefined), true);
});

test("Delete selected takes only ticked rows the filters show, folders opened inside them included", () => {
  const a = { ...item(), path: "/s/a/x" };
  const hidden = { ...item(), path: "/s/b/y" };
  const child = { ...item(), path: "/s/a/x/out", rel: "x/out" };
  const ticked = new Set(["/s/a/x", "/s/b/y", "/s/a/x/out"]);
  assert.deepEqual(chosenRows([a], new Map([[a.path, [child]]]), ticked).map((i) => i.path), ["/s/a/x", "/s/a/x/out"]);
  assert.equal(chosenRows([a], new Map(), ticked).some((i) => i.path === hidden.path), false);
});

test("a deferred preview's clone is locked until its check: the page unlocks it, and only a safe check makes it selectable", () => {
  const waiting = item({ blocked: "Checking git…", to_check: true });
  const log = { ...item({ path: "/s/a/dev.log", ticked: true }), kind: "file" as const };
  // Left as the API sent it (an older client), it can't be ticked or selected.
  assert.equal(cleanState(waiting, 0).locked, true);
  assert.deepEqual(initialTicks([waiting, log]).size, 1);
  // The page takes the lock off; the row is not ticked and not selectable until the check says safe.
  const [open, other] = unlockToCheck([waiting, log]);
  assert.equal(open.blocked, "");
  assert.equal(other, log);
  assert.equal(initialTicks([open]).size, 0);
  const checks = new Map<string, { state: "safe" | "unsafe" | "unknown"; lines: string[] } | null>([[open.path, null]]);
  assert.equal(selectable([open], checks).length, 0, "while the check is pending");
  checks.set(open.path, { state: "unsafe", lines: [] });
  assert.equal(selectable([open], checks).length, 0, "when it finds unpushed work");
  checks.set(open.path, { state: "safe", lines: [] });
  assert.equal(selectable([open], checks).length, 1);
});

test("a main clone found safe becomes selectable and tickable; before, or when unsafe, it stays kept", () => {
  const main = item({ label: "main clone of loft", opens: true });
  const safe = { state: "safe" as const, lines: [] };
  assert.equal(cleanState(main, 0, safe).locked, true, "kept until checked");
  assert.equal(selectable([main], new Map([[main.path, safe]])).length, 0);
  const after = afterSafeCheck(main, safe);
  assert.equal(cleanState(after, 0, safe).locked, false);
  assert.equal(cleanState(after, 0, safe).text, "Deletable · checked");
  assert.deepEqual(selectable([after], new Map([[main.path, safe]])).map((i) => i.path), [main.path]);
  assert.equal(afterSafeCheck(main, { state: "unsafe", lines: [] }), main);
  assert.equal(afterSafeCheck(main, null), main);
  assert.equal(afterSafeCheck(main), main);
});

test("a safe check result leaves the user's tick alone; only another result unticks; Status is warn, neutral or good", () => {
  assert.equal(unticksAfter({ state: "safe", lines: [] }), false);
  assert.equal(unticksAfter({ state: "unsafe", lines: [] }), true);
  assert.equal(unticksAfter({ state: "unknown", lines: [] }), true);
  const clone = item({});
  const log = { ...item(), kind: "file" as const };
  assert.equal(statusTone(clone, true), "warn");
  assert.equal(statusTone(clone, false, null), "neutral");
  assert.equal(statusTone(clone, false, { state: "unsafe", lines: [] }), "neutral");
  assert.equal(statusTone(clone, false, { state: "safe", lines: [] }), "good");
  assert.equal(statusTone(log, false), "good");
});

test("Clean's one status line counts the workspaces it measures, then the git checks, then says nothing", () => {
  assert.equal(cleanProgress(true, null, null), "Measuring workspaces…");
  assert.equal(cleanProgress(true, 8, null), "Measuring 8 workspaces…");
  assert.equal(cleanProgress(true, 1, null), "Measuring 1 workspace…");
  assert.equal(cleanProgress(false, 8, { done: 2, total: 5 }), "Checking git on 3 of 5 clones");
  assert.equal(cleanProgress(false, 8, { done: 0, total: 1 }), "Checking git on 1 of 1 clone");
  assert.equal(cleanProgress(false, 8, { done: 5, total: 5 }), "");
  assert.equal(cleanProgress(false, 8, null), "");
});

test("the sizes' age reads how long ago, and says when old ones are measured again", () => {
  assert.equal(sizesAge(null), "");
  assert.equal(sizesAge({ measured_at: null, measuring: false }), "Sizes measured just now");
  assert.equal(sizesAge({ measured_at: new Date(Date.now() - 5 * 60e3).toISOString(), measuring: true }), "Sizes measured 5m ago · measuring again…");
});

test("new sizes change only the size and last change of the rows they match", () => {
  const items = withSizes([item({ path: "/a", label: "kept" }), item({ path: "/b" })], [{ ...item({ path: "/a", label: "other" }), bytes: 9, changed: "new" }]);
  assert.deepEqual(items.map((i) => [i.path, i.bytes, i.changed, i.label]), [["/a", 9, "new", "kept"], ["/b", 1, "", ""]]);
});

test("a running log's run line says what it did last: the list that grew, else what it said before", () => {
  const line = (rel: string) => ({ agent: "a", path: `/s/a/${rel}`, rel, bytes: 1_000_000, error: null, command: "" });
  const skip = (rel: string) => ({ agent: "a", rel, reason: "kept: 1 commit not pushed" });
  // A sweep starts with its plan's skips all at once: not a step.
  let n = cleanNow({ lines: [], skipped: [skip("old-1"), skip("old-2")] }, null);
  assert.equal(n.text, "Checking…");
  n = cleanNow({ lines: [], skipped: [skip("old-1"), skip("old-2"), skip("loft-wt849")] }, n);
  assert.equal(n.text, "Skipped loft-wt849");
  n = cleanNow({ lines: [line("target")], skipped: [skip("old-1"), skip("old-2"), skip("loft-wt849")] }, n);
  assert.equal(n.text, "Removed /s/a/target (1.0 MB)");
  // Nothing new since: it still says the same.
  assert.equal(cleanNow({ lines: [line("target")], skipped: [skip("old-1"), skip("old-2"), skip("loft-wt849")] }, n).text, n.text);
  // A log opened mid-run starts at its last removal.
  assert.equal(cleanNow({ lines: [line("a"), line("b")], skipped: [skip("x")] }, null).text, "Removed /s/a/b (1.0 MB)");
});

test("only Clean's own runs are the user's clean, not a sweep's", () => {
  assert.deepEqual(["Clean", "Clean all", "Daily sweep", "Sweep before update"].map((what) => userClean({ what })), [true, true, false, false]);
});

test("the log on screen follows its own run: a sweep's never replaces the user's clean's, nor the other way round", () => {
  const log = (what: string, sweep: boolean | undefined, removed: number) => ({ at: null, what, running: true, sweep, lines: [], skipped: [], freed_bytes: 0, removed, failed: 0 });
  const sweep = log("Daily sweep", true, 1);
  const clean = log("Clean", false, 1);
  assert.equal(followLog(sweep, log("Daily sweep", true, 2))?.removed, 2);
  assert.equal(followLog(sweep, clean), sweep);
  assert.equal(followLog(clean, sweep), clean);
  assert.equal(followLog(null, sweep), null);
  // An older Loft sends no `sweep`: its one log is the user's clean.
  assert.equal(followLog(log("Clean", undefined, 1), log("Clean", false, 3))?.removed, 3);
});
