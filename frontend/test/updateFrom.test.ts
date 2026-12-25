import assert from "node:assert/strict";
import { test } from "node:test";
import type { UpdateStatus } from "../src/lib/api.ts";
import { SWITCH_WARNING, runningOn, switches, updateNotice, updateView } from "../src/lib/updateFrom.ts";

const status = (s: Partial<UpdateStatus>): UpdateStatus => ({ phase: "up_to_date", current: "abc1234", latest: null, running_agents: 0, error: null, why: null, ...s });

test("the status names the branch Loft follows and the commit it runs", () => {
  assert.equal(runningOn(status({ branch: "develop" })), "follows develop · runs abc1234");
  assert.equal(runningOn(status({ branch: null })), "runs abc1234", "detached");
  assert.equal(runningOn(status({})), "runs abc1234", "an older server");
  assert.equal(updateView(status({ branch: "main" }))?.title, "Running abc1234 from main, the latest commit.");
  assert.equal(updateView(status({ phase: "waiting", branch: "develop", latest: "def5678", running_agents: 2 }))?.title, "def5678 from develop is available. Installs once 2 agents finish.");
});

test("a refused switch or a failed build says why", () => {
  assert.equal(updateView(status({ phase: "blocked", why: "There's no branch nope on origin." }))?.title, "There's no branch nope on origin.");
  assert.equal(updateView(status({ phase: "error", error: "`cargo build` failed" }))?.label, "update failed");
  assert.equal(updateView(status({ phase: "disabled" })), null);
});

test("a switch is warned about before it's saved, also going back, without naming the branch", () => {
  assert.equal(switches("main", "main"), false, "the branch it follows");
  assert.equal(switches(" ", "main"), false, "empty follows the checkout");
  assert.equal(switches("develop", "main"), true);
  assert.equal(switches(" main ", "develop"), true);
  assert.equal(switches("main", ""), true, "detached: any branch is a switch");
  // An alert: the same words on every keystroke, so a screen reader doesn't read it again.
  assert.equal(SWITCH_WARNING, "Saving switches Loft to this branch: it rebuilds and restarts once no agent runs. An older branch may not read data a newer build wrote.");
});

test("the waiting label is short enough for the top bar's pill, and its menu says what it waits for", () => {
  assert.equal(updateView(status({ phase: "waiting", latest: "def5678" }))?.label, "update waiting");
  assert.equal(updateView(status({ phase: "waiting", latest: "def5678", running_agents: 6 }))?.state, "Waiting for 6 agents");
  assert.equal(updateView(status({ phase: "waiting", latest: "def5678", running_agents: 1 }))?.state, "Waiting for 1 agent");
});

test("the top bar's notice says the step an update is on, the same in the pill and Help, with a word for narrow bars", () => {
  const building = status({ phase: "updating", latest: "def5678", step: "Building backend", step_since: "2026-12-09T10:00:00Z" });
  assert.equal(updateNotice(building)?.label, "Building backend");
  assert.equal(updateNotice(building)?.title, "Building backend. Building def5678; loft restarts when done.");
  assert.equal(updateNotice(status({ phase: "updating", latest: "def5678" }))?.label, "updating…", "no step yet");
  assert.equal(updateNotice(status({})), null, "up to date: no notice");
  assert.equal(updateNotice(building)?.word, "updating");
  assert.equal(updateNotice(status({ phase: "available", latest: "def5678" }))?.word, "update");
  assert.equal(updateNotice(status({ phase: "error", error: "Building web failed: boom" }))?.word, "failed");
});

test("a failed restart's reason reads as a sentence", () => {
  assert.equal(updateView(status({ phase: "restart", why: "restart failed: no binary" }))?.title, "Restart failed: no binary");
});
