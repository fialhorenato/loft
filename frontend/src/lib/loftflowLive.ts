// LoftFlow Live (#1034), without React: the tickets of a project's Deliveries, what each node of the agent graph says
// about them, and a ticket's thread of rounds, all from Live work (`GET /api/deliveries/live`) and each ticket's log.
import type { LiveDelivery, LiveStep } from "./liveWork.ts";

/** A line of a ticket's log: `by` a role ("dev", "qa", …, or "ci") did `what` ("built", "fixed", "pass" or "changes") at `at`. */
export type TicketEvent = { at: string; by: string; what: string; note?: string };

/** A ticket in Delivery, as Live shows it: where it is (`step`, "Build" or "QA + Security"), its log, and the runs on it now. */
export type LiveTicket = {
  number: number;
  title: string;
  state: string;
  step: string | null;
  /** Its rounds of changes, from its log. */
  rounds: number;
  log: TicketEvent[];
  /** The agents whose run is on it now. */
  runs: LiveStep[];
  /** Only its CI is left, since then. */
  ci: string | null;
  done: boolean;
  /** The roles that check it (a role with a label only on a ticket that carries it); null when not sent. */
  reviewers: string[] | null;
};

const MOVING = ["started", "review", "changes", "closing", "needs_human"];

/** The tickets of `project`'s Deliveries under way: those moving now, in Delivery order, and those finished, last
 *  finished first. Tickets not started yet aren't in either. */
export function liveTickets(deliveries: LiveDelivery[], project: string): { moving: LiveTicket[]; finished: LiveTicket[] } {
  const all = deliveries
    .filter((d) => d.project === project)
    .flatMap((d) =>
      (d.tickets ?? []).map((t): LiveTicket => ({
        number: t.number,
        title: t.title,
        state: t.state,
        step: t.step ?? null,
        // Its changes rounds from its log, not the Delivery's count: a resume starts that over but keeps the log.
        rounds: (t.log ?? []).filter((e) => e.what === "changes").length,
        log: t.log ?? [],
        runs: d.steps.filter((s) => s.ticket === t.number),
        ci: t.waiting_for_ci ? (t.ci_since ?? null) : null,
        done: t.state === "closed",
        reviewers: t.reviewers ?? null,
      })),
    );
  const last = (t: LiveTicket) => t.log[t.log.length - 1]?.at ?? "";
  return {
    moving: all.filter((t) => MOVING.includes(t.state)),
    finished: all.filter((t) => t.done && t.log.length > 0).sort((a, b) => last(b).localeCompare(last(a))),
  };
}

/** A ticket row's state word: its step now, Waiting for CI, Waits for you, what it waits for with nobody on it, or
 *  Closed. */
export function ticketWord(t: LiveTicket): string {
  if (t.done) return "Closed";
  if (t.state === "needs_human") return "Waits for you";
  if (t.ci) return "Waiting for CI";
  if (t.runs.length === 0) return waitWord(t);
  if (t.state === "changes") return "Back to the Dev";
  return t.step ?? "Build";
}

/** What a ticket nobody is on now waits for: "Waits for you", "Waiting for the Dev", "Waiting for QA + Security". */
function waitWord(t: LiveTicket): string {
  if (t.state === "needs_human") return "Waits for you";
  if (t.state === "review" || t.state === "closing") return `Waiting for ${t.step ?? "the checks"}`;
  return "Waiting for the Dev";
}

/** How a ticket's row looks: `done`, waits for `you` (warn), `moving` (an agent or its CI on it, accent) or `waiting`. */
export function ticketTone(t: LiveTicket): "done" | "you" | "moving" | "waiting" {
  if (t.done) return "done";
  if (t.state === "needs_human") return "you";
  return t.ci || t.runs.length > 0 ? "moving" : "waiting";
}

/** Its last round went to the user, not back to the Dev: too many rounds. */
export const sentToYou = (t: LiveTicket) => t.state === "needs_human" && t.log[t.log.length - 1]?.what === "changes";

/** The round it's on, from its changes rounds: the thread's last. A ticket sent to the user stays on its last round:
 *  no next one started. */
export const roundNow = (t: LiveTicket) => (sentToYou(t) ? t.rounds : t.rounds + 1);

/** "Round 2". */
export const roundOf = (t: LiveTicket) => `Round ${roundNow(t)}`;

/** A role an agent has on the team, by its agent's id: the graph's nodes are roles. */
export type RoleOf = (agentId: string) => string | null;

/** A line of a ticket's thread: a log line (`at` its index in the log), the loop back to the Dev after changes (or to
 *  the user, `toYou`), a round's heading, a run on it now or its CI, what it waits for with nobody on it, or its end. */
export type ThreadLine =
  | { kind: "round"; n: number }
  | { kind: "event"; at: number; by: string; what: string; note?: string; took: number | null }
  | { kind: "loop"; at: number; toYou: boolean }
  | { kind: "now"; by: string | null; since: string | null }
  | { kind: "ci"; since: string | null }
  | { kind: "wait"; word: string }
  | { kind: "done" };

/** A ticket's thread: its log in rounds, a changes verdict followed by the loop back to the Dev and the next round,
 *  then what runs on it now (or its CI, or what it waits for), or its end. A round's heading is never the last line:
 *  a ticket sent to the user ends on that loop line. `took`: from the line it answers (the submit, or the changes it
 *  fixes) to this one, in ms. */
export function thread(t: LiveTicket, roleOf: RoleOf): ThreadLine[] {
  const out: ThreadLine[] = [{ kind: "round", n: 1 }];
  const toYou = sentToYou(t);
  let round = 1;
  let from: string | null = null;
  t.log.forEach((e, i) => {
    const took = from && e.at ? Math.max(0, Date.parse(e.at) - Date.parse(from)) : null;
    out.push({ kind: "event", at: i, by: e.by, what: e.what, note: e.note, took });
    if (e.by === "dev") from = e.at;
    if (e.what === "changes") {
      // Every reviewer of the round stopped: the Dev's fix answers this.
      from = e.at;
      const last = toYou && i === t.log.length - 1;
      out.push({ kind: "loop", at: i, toYou: last });
      if (!last) out.push({ kind: "round", n: ++round });
    }
  });
  if (t.done) out.push({ kind: "done" });
  else if (t.ci) out.push({ kind: "ci", since: t.ci });
  else if (t.runs.length) for (const r of t.runs) out.push({ kind: "now", by: roleOf(r.agent_id), since: r.since });
  else if (!toYou) out.push({ kind: "wait", word: waitWord(t) });
  return out;
}

/** A node's live state: `run` (working now), `ok`, `fail` (asked for changes), `skip` (the ticket skips it), or none
 *  (not reached yet). */
export type Tone = "run" | "ok" | "fail" | "skip";
export type NodeState = { tone: Tone; what: string; since?: string | null; took?: number | null };

/** What each role's node says about ticket `t` at log line `at` (its whole log and the runs on it now when null): each
 *  role's last line in that round, a changes verdict lit red, the runs now working, and each of the flow's `checks`
 *  roles that doesn't check this ticket skipped. A new round starts with the Dev's submit after a changes verdict
 *  (logged "built" before a resume told it apart), so the checks of the round before clear then. */
export function nodeStates(t: LiveTicket, roleOf: RoleOf, at: number | null = null, checks: string[] = []): Map<string, NodeState> {
  const m = new Map<string, NodeState>();
  const end = at ?? t.log.length - 1;
  let from: string | null = null;
  t.log.slice(0, end + 1).forEach((e) => {
    if (e.by === "dev") for (const k of [...m.keys()]) if (k !== "dev") m.delete(k);
    const took = from && e.at ? Math.max(0, Date.parse(e.at) - Date.parse(from)) : null;
    m.set(e.by, { tone: e.what === "changes" ? "fail" : "ok", what: e.what, took });
    if (e.by === "dev" || e.what === "changes") from = e.at;
  });
  if (at === null) for (const r of t.runs) {
    const role = roleOf(r.agent_id);
    if (role) m.set(role, { tone: "run", what: "working", since: r.since });
  }
  // A check role of the flow that doesn't check this ticket (by its label) is skipped.
  if (t.reviewers) for (const r of checks) if (!t.reviewers.includes(r) && !m.has(r)) m.set(r, { tone: "skip", what: "skipped" });
  return m;
}

/** Which tickets each role's agent is on now, across the project's Deliveries: the graph with every ticket. */
export function chipsByRole(tickets: LiveTicket[], roleOf: RoleOf): Map<string, number[]> {
  const m = new Map<string, number[]>();
  for (const t of tickets) for (const r of t.runs) {
    const role = roleOf(r.agent_id);
    if (role && !m.get(role)?.includes(t.number)) m.set(role, [...(m.get(role) ?? []), t.number]);
  }
  return m;
}

/** A log line in words, for the thread and the nodes: "Built it", "Passed", "Asked for changes"; the CI's "Failed". */
export function eventWords(by: string, what: string): string {
  if (by === "ci") return what === "pass" ? "Passed" : "Failed";
  return { built: "Built it", fixed: "Fixed it", pass: "Passed", changes: "Asked for changes", working: "Working", skipped: "Skipped" }[what] ?? what;
}
