import assert from "node:assert/strict";
import { test } from "node:test";
import { endsSent, heldRestart, heldRuns, restartDisabled, restartHeld } from "../src/lib/restartButton.ts";

const s = (running_agents: number, why: string | null = null) => ({ running_agents, why });

test("the button is on when idle", () => assert.equal(restartDisabled(s(0), false), false));
test("it is off while agents run", () => assert.equal(restartDisabled(s(2, "2 agents are running; restarts when they finish"), false), true));
test("it is off while a restart is in progress", () => assert.equal(restartDisabled(s(0), true), true));
test("a failed restart's old reason doesn't free it: a sent restart ends only on a read that began a second after it returned (#1106)", () => {
  const failed = { phase: "restart", why: "restart failed: boom", error: null };
  assert.equal(restartDisabled(s(0, "restart failed: boom"), true), true, "still sent");
  // A read in flight at the click, or begun right after the request returned, holds the old status.
  assert.equal(endsSent(failed, failed, 10_000, 9_500), false);
  assert.equal(endsSent(failed, failed, 10_000, 10_999), false);
  assert.equal(endsSent({ phase: "updating", why: null, error: null }, failed, 10_000, 10_500), false, "even a change");
  // A second later: it failed again (the same reason), or the status moved on.
  assert.equal(endsSent(failed, failed, 10_000, 11_000), true);
  const waiting = { phase: "restart", why: "2 agents are running; restarts when they finish", error: null };
  assert.equal(endsSent(waiting, { phase: "restart", why: null, error: null }, 10_000, 11_000), true);
  // Nothing changed and nothing failed: still under way.
  assert.equal(endsSent({ phase: "restart", why: null }, { phase: "restart", why: null, error: null }, 10_000, 11_000), false);
});

test("a restart held by a sweep or clean says which and links to that run's log", () => {
  assert.deepEqual(heldRestart("sweeping"), { text: "Sweeping workspaces before the restart", log: "/settings/mac?log=sweep#workspaces" });
  assert.deepEqual(heldRestart("sweep"), { text: "Waiting for a sweep before the restart", log: "/settings/mac?log=sweep#workspaces" });
  assert.deepEqual(heldRestart("clean"), { text: "Waiting for a clean before the restart", log: "/settings/mac?log=clean#workspaces" });
});

test("a restart held by runs says how many, with no log", () => {
  assert.deepEqual(heldRestart("runs", 2), { text: "Waiting for 2 runs to finish before restarting", log: null });
  assert.deepEqual(heldRestart("runs", 1), { text: "Waiting for 1 run to finish before restarting", log: null });
  const since = "2026-12-04T10:00:00Z";
  assert.deepEqual(restartHeld({ before_restart: { what: "runs", since }, running_agents: 3 }), { text: "Waiting for 3 runs to finish before restarting", log: null, since });
});

test("it says how many new runs wait for the restart (#1131)", () => {
  const since = "2026-12-04T10:00:00Z";
  assert.equal(restartHeld({ before_restart: { what: "runs", since }, running_agents: 2, held_runs: 3 })?.text, "Waiting for 2 runs to finish before restarting; 3 new runs wait for it");
  assert.equal(heldRestart("runs", 1, 1).text, "Waiting for 1 run to finish before restarting; 1 new run waits for it");
  assert.equal(heldRuns(0), "");
});

test("the wait shows whenever before_restart is set, also while still updating", () => {
  const since = "2026-12-04T10:00:00Z";
  assert.deepEqual(restartHeld({ before_restart: { what: "sweeping", since } }), { text: "Sweeping workspaces before the restart", log: "/settings/mac?log=sweep#workspaces", since });
  assert.equal(restartHeld({ before_restart: null }), null);
  assert.equal(restartHeld({}), null);
});
