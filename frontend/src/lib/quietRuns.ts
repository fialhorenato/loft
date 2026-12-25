/** Quiet heartbeats in the chat: runs that ended with `heartbeat_ok` (nothing needed attention, nobody notified). */

import type { Message } from "./api";

type RunMessage = Pick<Message, "id" | "kind" | "role" | "run_id" | "content" | "created_at" | "meta">;

/** One quiet run: when it started, the note it gave `heartbeat_ok`, its cost, and the items to show when opened. */
export type QuietRun<T> = { id: string; at: string; note: string; cost: number | null; items: T[] };
/** `key` is its first message's id: one run split by a message sent meanwhile makes two folds. */
export type Fold<T> = { t: "quiet"; key: number; runs: QuietRun<T>[] };

/**
 * Folds consecutive quiet runs into one item. `msg` gives an item's (first) message. A quiet run keeps its tool rows,
 * cost line, any other text and the rest; its divider, `HEARTBEAT_OK` reply and the heartbeat notice go. Anything
 * else ends the fold, such as a permission card (stored without a run). A run that hit an error isn't quiet: it shows
 * as any other run.
 */
export function foldQuiet<T>(items: T[], msg: (it: T) => RunMessage): (T | Fold<T>)[] {
  const quiet = new Set<string>();
  for (const it of items) {
    const m = msg(it);
    if (m.run_id && m.kind === "notice" && m.meta?.heartbeat_ok) quiet.add(m.run_id);
  }
  for (const it of items) {
    const m = msg(it);
    if (m.run_id && m.kind === "error") quiet.delete(m.run_id);
  }
  if (!quiet.size) return items;
  const out: (T | Fold<T>)[] = [];
  let fold: Fold<T> | null = null;
  for (const it of items) {
    const m = msg(it);
    if (!m.run_id || !quiet.has(m.run_id)) {
      out.push(it);
      fold = null;
      continue;
    }
    if (!fold) out.push((fold = { t: "quiet", key: m.id, runs: [] }));
    let run = fold.runs.at(-1);
    if (run?.id !== m.run_id) fold.runs.push((run = { id: m.run_id, at: m.created_at, note: "", cost: null, items: [] }));
    if (m.kind === "run_start" || m.kind === "notice" || (m.kind === "text" && m.role === "assistant" && m.content.trim() === "HEARTBEAT_OK")) continue;
    if (m.kind === "tool_use" && String(m.meta?.name ?? "").endsWith("heartbeat_ok")) run.note = String(m.meta?.input?.note ?? "");
    if (m.kind === "run_end" && m.meta?.cost_usd != null) run.cost = Number(m.meta.cost_usd);
    run.items.push(it);
  }
  return out;
}

/** The fold's total cost, or null when no run reported one. */
export function foldCost(runs: { cost: number | null }[]): number | null {
  const known = runs.filter((r) => r.cost != null);
  return known.length ? known.reduce((s, r) => s + (r.cost ?? 0), 0) : null;
}

/** "8:00–9:30 AM": a range of two clock times, with a shared AM/PM (or other suffix) written once. */
export function fmtRange(from: string, to: string): string {
  const suffix = (t: string) => t.match(/\D*$/)![0];
  const s = suffix(from);
  return s && s === suffix(to) ? `${from.slice(0, -s.length)}–${to}` : `${from}–${to}`;
}
