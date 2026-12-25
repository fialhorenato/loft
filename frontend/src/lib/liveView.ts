/** The Live view without React: a team's hub, and each agent's card (state, text, since, order, link). */
import type { Agent, PermissionRequest } from "./api";
import type { LiveStep, LiveWait, LiveWork } from "./liveWork.ts";
import { ticketState } from "./specViews.ts";
import { NEEDS_YOU_LABEL } from "./taskStatus.ts";
import { teamOf } from "./team.ts";

export type LiveAgent = Pick<
  Agent,
  "id" | "name" | "project" | "avatar" | "status" | "status_text" | "last_run_at"
> & Partial<Pick<Agent, "group" | "projects" | "role" | "running" | "waiting_on" | "waiting_since">>;

/** `error`: its run failed. It is a Needs you card, sorted with them, with an Error chip. */
export type LiveState = "needs_you" | "error" | "working" | "waiting" | "idle";

export const STATE_LABEL: Record<LiveState, string> = { needs_you: NEEDS_YOU_LABEL, error: "Error", working: "Working", waiting: "Waiting", idle: "Idle" };

/** Needs you (and Error) first, then Working, Waiting, and Idle last. */
const RANK: Record<LiveState, number> = { needs_you: 0, error: 0, working: 1, waiting: 2, idle: 3 };

/** What an agent is on in a Delivery, from Live work: the step its run is on ("#977 Quiet fold" and "Review", since that
 *  run started), or the submitted ticket whose review or CI it waits on (`waits`). The step is apart from the ticket so a
 *  card can cut a long title and still show it; with no ticket, `line` says what it does and there is no step. */
export type DeliveryWork = { line: string; step: string | null; since: string | null; waits: boolean };

/** A step's line and step. Live work's "what" ("handing out tickets") is written to follow a name on Home; on a card it
 *  stands alone, so it starts with a capital. */
function workOf(s: Pick<LiveStep, "ticket" | "title" | "what" | "step">, since: string | null, waits: boolean): DeliveryWork {
  if (s.ticket === null) {
    const what = (s.what ?? "").trim();
    return { line: what.charAt(0).toUpperCase() + what.slice(1), step: null, since, waits };
  }
  return { line: s.title ? `#${s.ticket} ${s.title}` : `#${s.ticket}`, step: s.step || null, since, waits };
}

/** What a submitted ticket waits on, in its LoftFlow step with the Delivery card's words ("QA + Security · waiting for
 *  CI"); without a step (no LoftFlow checks, or an older server) just the wait. */
function waitStep(w: LiveWait): string {
  if (w.step) return ticketState({ state: "review", waiting_for_ci: w.on === "ci", step: w.step }).text;
  return w.on === "ci" ? "Waiting for CI" : "Waiting for review";
}

/** Each agent's Delivery work, by agent id: a step its run is on before a ticket it waits on, the first of each. */
export function deliveryWork(work: Pick<LiveWork, "deliveries"> | null): Map<string, DeliveryWork> {
  const m = new Map<string, DeliveryWork>();
  for (const d of work?.deliveries ?? []) {
    for (const s of d.steps) if (!m.has(s.agent_id)) m.set(s.agent_id, workOf(s, s.since, false));
  }
  for (const d of work?.deliveries ?? []) {
    for (const w of d.waiting ?? []) {
      if (!m.has(w.agent_id)) m.set(w.agent_id, workOf({ ...w, what: null, step: waitStep(w) }, w.since, true));
    }
  }
  return m;
}

/** An agent's state: waiting for a permission or the user's answers is Needs you; running is Working, or Waiting once
 *  it has replied and waits on background work; a failed run is Error; not running while a ticket it submitted waits
 *  on its review or CI is Waiting; anything else is Idle. */
export function stateOf(a: LiveAgent, work?: DeliveryWork): LiveState {
  if (a.status === "waiting") return "needs_you";
  if (a.running && a.waiting_on?.length) return "waiting";
  if (a.running) return "working";
  if (a.status === "error") return "error";
  if (work?.waits) return "waiting";
  return "idle";
}

/** Each agent's oldest pending ask (a permission or questions for the user): its id and when it was made. */
export type Ask = { id: string; at: string };

export function pendingAsks(asks: Pick<PermissionRequest, "id" | "agent_id" | "status" | "created_at">[]): Map<string, Ask> {
  const m = new Map<string, Ask>();
  for (const r of asks) {
    if (r.status !== "pending") continue;
    const t = m.get(r.agent_id);
    if (!t || r.created_at < t.at) m.set(r.agent_id, { id: r.id, at: r.created_at });
  }
  return m;
}

/** Since when it has been in that state: its oldest pending permission for Needs you (none for a grill or LoftFlow
 *  ask); for Waiting, the ticket's wait or its
 *  own; for Working, its Delivery step's run, else its run's start. Error and Idle have none: an agent doesn't say
 *  when its last run ended. */
export function sinceOf(a: LiveAgent, state = stateOf(a), asks: Map<string, Ask> = new Map(), work?: DeliveryWork): string | null {
  if (state === "needs_you") return asks.get(a.id)?.at ?? null;
  if (state === "waiting") return work?.waits ? work.since : (a.waiting_since ?? a.last_run_at);
  if (state === "working") return work?.since ?? a.last_run_at;
  return null;
}

/** Where a card leads: a Needs you card to its pending permission's Needs you item, else to the Needs you list (a
 *  grill or LoftFlow ask); every other card to the agent's chat, where an Error card's failed run shows. */
export function hrefOf(a: LiveAgent, state: LiveState, asks: Map<string, Ask> = new Map()): string {
  if (state !== "needs_you") return `/agents/${encodeURIComponent(a.id)}`;
  const ask = asks.get(a.id);
  return ask ? `/needs-you?item=${encodeURIComponent(`permission:${ask.id}`)}` : "/needs-you";
}

export type LiveCard = { agent: LiveAgent; state: LiveState; label: string; line: string; step: string | null; since: string | null; dim: boolean; href: string };

/** An agent's card. Its second line is its Delivery ticket and step while it works on one or waits on its review or
 *  CI, else its status line. */
export function cardOf(a: LiveAgent, asks: Map<string, Ask> = new Map(), work?: DeliveryWork): LiveCard {
  const state = stateOf(a, work);
  const onDelivery = !!work && (state === "working" || state === "waiting");
  return {
    agent: a,
    state,
    label: STATE_LABEL[state],
    line: onDelivery ? work.line : a.status_text.trim(),
    step: onDelivery ? work.step : null,
    since: sinceOf(a, state, asks, work),
    dim: state === "idle",
    href: hrefOf(a, state, asks),
  };
}

/** The line from the hub to a card, on wide screens: Working in the plain line colour, Needs you in the attention colour,
 *  Error in the bad one. Waiting and Idle cards get none. */
export type LineTone = "line" | "warn" | "bad";
export const LINE_TONE: Partial<Record<LiveState, LineTone>> = { working: "line", needs_you: "warn", error: "bad" };

/** A curve from the hub's edge (x0, y0) to a card's left edge (x1, y1). It leaves and arrives level, and every point
 *  stays between x0 and x1, so it never reaches into the hub or a card. */
export function linePath(x0: number, y0: number, x1: number, y1: number): string {
  const k = (x1 - x0) * 0.55;
  const r = (n: number) => Math.round(n * 10) / 10;
  return `M${r(x0)} ${r(y0)} C${r(x0 + k)} ${r(y0)} ${r(x1 - k)} ${r(y1)} ${r(x1)} ${r(y1)}`;
}

/** The team's Lead, or null when it has none. */
export const leadOf = (agents: LiveAgent[], team: string): LiveAgent | null => agents.find((a) => teamOf(a) === team && a.role === "lead") ?? null;

/** The Live view's link, glided to `team` (the group of the agent or page it's on) when there is one. */
export const liveHref = (team?: string | null) => (team ? `/live?team=${encodeURIComponent(team)}` : "/live");

export type LiveTeam = { team: string; hub: { lead: LiveCard } | { name: string }; cards: LiveCard[] };

/** The team's hub (its Lead, or its name) and a card for each of its other agents, in state order, then by name. */
export function liveTeam(agents: LiveAgent[], team: string, asks: Map<string, Ask> = new Map(), work: Map<string, DeliveryWork> = new Map()): LiveTeam {
  const lead = leadOf(agents, team);
  const cards = agents
    .filter((a) => teamOf(a) === team && a !== lead)
    .map((a) => cardOf(a, asks, work.get(a.id)))
    .sort((x, y) => RANK[x.state] - RANK[y.state] || x.agent.name.localeCompare(y.agent.name, undefined, { sensitivity: "base" }));
  return { team, hub: lead ? { lead: cardOf(lead, asks, work.get(lead.id)) } : { name: team }, cards };
}
