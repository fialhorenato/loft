// Settings → Disk's notes/ + scratch/ warning: 500 MB by default, and Clean marks the agents past it.
import { test } from "node:test";
import assert from "node:assert/strict";
import { NOTES_WARN_MB, notesWarnMbError } from "../src/lib/format.ts";
import { initialFilter, notesHighlight, notesOver, notesWarnText } from "../src/lib/clean.ts";

const row = (agent: string, rel: string) => ({
  agent, path: `/s/${agent}/${rel}`, rel, name: rel, kind: "folder" as const, bytes: 1, changed: "", command: "",
  label: "", note: "", warning: "", ticked: false, blocked: "", opens: false, doubt: false, ignored: [] as string[],
});
const sizes = (agents: { id: string; notes_bytes: number }[]) => ({
  agents: agents.map((a) => ({ ...a, name: a.id, bytes: 0, busy: false, processes: 0 })),
  free_bytes: null, low_disk_bytes: 0, notes_warn_bytes: 500_000_000, sccache: { installed: false, bytes: 0, limit_bytes: 0 },
});

test("the warning defaults to 500 MB and takes only a whole number of MB from 1 to 1000000", () => {
  assert.equal(NOTES_WARN_MB.default, 500);
  for (const ok of [1, 500, 1_000_000]) assert.equal(notesWarnMbError(ok), null, String(ok));
  for (const bad of [0, 2.5, 1_000_001, NaN]) {
    assert.equal(notesWarnMbError(bad), "The notes/ + scratch/ warning must be a whole number of MB from 1 to 1000000", String(bad));
  }
});

test("only agents over the warning are marked, with what they take", () => {
  const over = notesOver(sizes([{ id: "big", notes_bytes: 620_000_000 }, { id: "at", notes_bytes: 500_000_000 }, { id: "small", notes_bytes: 10 }]));
  assert.deepEqual([...over], [["big", 620_000_000]]);
  assert.equal(notesOver(null).size, 0, "before sizes load");
});

test("Clean highlights that agent's notes and scratch rows, not its other rows or other agents'", () => {
  const over = new Map([["big", 620_000_000]]);
  assert.equal(notesHighlight(row("big", "notes"), 0, over), true);
  assert.equal(notesHighlight(row("big", "scratch"), 0, over), true);
  assert.equal(notesHighlight(row("big", "scratch/412"), 0, over), true, "scratch entries are listed one by one");
  assert.equal(notesHighlight(row("big", "scratchpad"), 0, over), false);
  assert.equal(notesHighlight(row("big", "loft"), 0, over), false);
  assert.equal(notesHighlight(row("big", "scratch"), 1, over), false, "a folder opened inside");
  assert.equal(notesHighlight(row("small", "notes"), 0, over), false);
});

test("the line above the agent says how big, the warning, and that nothing is deleted for it", () => {
  assert.equal(notesWarnText("Loft Dev", 620_000_000, 500_000_000), "Loft Dev: notes/ + scratch/ take 620 MB, over the 500 MB warning in Settings → Disk. Nothing is deleted for it: tick what to delete.");
});

test("Needs you's link opens Clean with that agent picked", () => {
  assert.deepEqual(initialFilter("?agent=a1"), { agent: "a1", type: "", deletable: false });
  assert.deepEqual(initialFilter(""), { agent: "", type: "", deletable: false });
});
