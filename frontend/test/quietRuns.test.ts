// Run with `pnpm test` (Node's own test runner; Node strips the types).
import { test } from "node:test";
import assert from "node:assert/strict";
import { fmtRange, foldCost, foldQuiet } from "../src/lib/quietRuns.ts";

type M = { id: number; kind: string; role: string; run_id: string | null; content: string; created_at: string; meta: Record<string, any> };
let id = 0;
const m = (run_id: string | null, kind: string, role = "system", meta: Record<string, any> = {}, content = ""): M =>
  ({ id: ++id, kind, role, run_id, content, created_at: `2026-12-07T0${run_id?.at(-1) ?? 0}:00:00Z`, meta });

/** A heartbeat run: quiet ends with the heartbeat notice; otherwise the agent did work and told the user. */
function run(r: string, quiet: boolean, cost = 0.1): M[] {
  const tail = quiet ? [m(r, "notice", "system", { heartbeat_ok: true })] : [];
  return [
    m(r, "run_start", "system", { trigger: "schedule" }),
    m(r, "tool_use", "assistant", { name: "Bash" }),
    m(r, "tool_use", "assistant", quiet ? { name: "mcp__loft__heartbeat_ok", input: { note: `checked ${r}` } } : { name: "Edit" }),
    m(r, "text", "assistant", {}, quiet ? "HEARTBEAT_OK" : "Built it: PR #2171."),
    m(r, "run_end", "system", { cost_usd: cost }),
    ...tail,
  ];
}
const fold = (msgs: M[]) => foldQuiet(msgs, (x) => x as any);
const shape = (out: ReturnType<typeof fold>) => out.map((x) => ("t" in x ? `fold:${x.runs.map((r) => r.id).join(",")}` : x.kind));

test("consecutive quiet runs fold into one item with each run's note, cost and rows", () => {
  const out = fold([...run("r1", true, 1.3), ...run("r2", true, 0.08), ...run("r3", true, 0.07)]);
  assert.deepEqual(shape(out), ["fold:r1,r2,r3"]);
  const runs = (out[0] as any).runs;
  assert.deepEqual(runs.map((r: any) => r.note), ["checked r1", "checked r2", "checked r3"]);
  assert.equal(runs[0].at, "2026-12-07T01:00:00Z");
  // The divider, the HEARTBEAT_OK reply and the notice go; tool rows and the cost line stay.
  assert.deepEqual(runs[0].items.map((x: M) => x.kind), ["tool_use", "tool_use", "run_end"]);
  assert.equal(foldCost(runs)?.toFixed(2), "1.45");
});

test("a run that did work splits quiet runs into two folds and shows as before", () => {
  const work = run("r2", false);
  const out = fold([...run("r1", true), ...work, ...run("r3", true)]);
  assert.deepEqual(shape(out), ["fold:r1", "run_start", "tool_use", "tool_use", "text", "run_end", "fold:r3"]);
  assert.deepEqual(out.slice(1, 6), work);
});

test("a message from the user ends the fold too", () => {
  assert.deepEqual(shape(fold([...run("r1", true), m(null, "text", "user"), ...run("r2", true)])), ["fold:r1", "text", "fold:r2"]);
});

test("a single quiet run is a fold of one", () => {
  const out = fold(run("r1", true));
  assert.deepEqual(shape(out), ["fold:r1"]);
});

test("a run still going (no heartbeat notice yet) shows as a normal run, and folds once it ends quietly", () => {
  const going = run("r2", true).slice(0, -1);
  assert.deepEqual(shape(fold([...run("r1", true), ...going])), ["fold:r1", "run_start", "tool_use", "tool_use", "text", "run_end"]);
  assert.deepEqual(shape(fold([...run("r1", true), ...run("r2", true)])), ["fold:r1,r2"]);
});

test("no quiet runs: the items come back as they were", () => {
  const msgs = [...run("r1", false)];
  assert.equal(fold(msgs), msgs);
});

test("a reply of HEARTBEAT_OK without the tool has no note, and unknown cost stays unknown", () => {
  const msgs = run("r1", true).filter((x) => x.meta?.name !== "mcp__loft__heartbeat_ok");
  msgs.find((x) => x.kind === "run_end")!.meta = {};
  const runs = (fold(msgs)[0] as any).runs;
  assert.equal(runs[0].note, "");
  assert.equal(foldCost(runs), null);
});

test("a quiet run keeps any text other than the HEARTBEAT_OK ack, to show when its row opens", () => {
  const msgs = run("r1", true);
  const found = m("r1", "text", "assistant", {}, "CI is red on main; it's the flaky signal test, already ticketed.");
  msgs.splice(2, 0, found);
  const runs = (fold(msgs)[0] as any).runs;
  assert.ok(runs[0].items.includes(found));
  assert.ok(!runs[0].items.some((x: M) => x.content === "HEARTBEAT_OK"));
});

test("a run that hit an error isn't folded", () => {
  const msgs = run("r1", true);
  msgs.splice(2, 0, m("r1", "error", "system"));
  const out = fold([...msgs, ...run("r2", true)]);
  assert.equal(out.length, msgs.length + 1);
  assert.deepEqual(shape(out).at(-1), "fold:r2");
});

test("a permission card (stored without a run) stays in view and ends the fold", () => {
  const msgs = run("r1", true);
  msgs.splice(2, 0, m(null, "permission", "system"));
  assert.deepEqual(shape(fold(msgs)), ["fold:r1", "permission", "fold:r1"]);
});

test("a user message sent mid-run splits it into two folds with different keys", () => {
  const msgs = run("r1", true);
  msgs.splice(2, 0, m(null, "text", "user", {}, "how's it going?"));
  const out = fold(msgs);
  assert.deepEqual(shape(out), ["fold:r1", "text", "fold:r1"]);
  assert.notEqual((out[0] as any).key, (out[2] as any).key);
});

test("a time range writes a shared AM/PM once", () => {
  assert.equal(fmtRange("8:00 AM", "9:30 AM"), "8:00–9:30 AM");
  assert.equal(fmtRange("8:00\u202fAM", "9:30\u202fAM"), "8:00–9:30\u202fAM");
  assert.equal(fmtRange("11:30 AM", "1:00 PM"), "11:30 AM–1:00 PM");
  assert.equal(fmtRange("08:00", "09:30"), "08:00–09:30");
});
