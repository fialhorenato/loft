/** The Home's Live work, without React: what `GET /api/deliveries/live` sends and how a row reads it. */
import type { IssueDelivery } from "./api";

/** An agent whose run is on a step of the Delivery now: on a ticket, in its LoftFlow `step` ("Build", "QA + Security"), or
 *  doing `what` without one (the final review), since `since` (RFC 3339) when that run started. A Stalled Delivery's
 *  names the Dev it stalled on, since it stalled. */
export type LiveStep = { agent_id: string; agent_name: string; ticket: number | null; title: string | null; what: string | null; step?: string | null; since: string | null };

/** A submitted ticket's Dev, not running: it waits `on` the ticket's review, or its CI once its reviewers passed, in its
 *  LoftFlow `step` ("QA + Security"; null without checks, missing from older servers), since `since`. */
export type LiveWait = { agent_id: string; agent_name: string; ticket: number; title: string; on: "review" | "ci"; step?: string | null; since: string | null };

/** A Delivery under way: its card's fields, plus its title, its spec's Loft issue (null when Loft has none), its project, its
 *  steps and who waits on a review or CI (`waiting`, missing from older servers). */
export type LiveDelivery = Omit<IssueDelivery, "spec"> & {
  repo: string;
  spec: number;
  standalone: boolean;
  title: string;
  issue_id: string | null;
  project: string;
  created_at: string;
  steps: LiveStep[];
  waiting?: LiveWait[];
};

/** An agent running with no Delivery step: its status line as `what`. */
export type LiveAgent = { agent_id: string; agent_name: string; what: string; since: string | null };

export type LiveWork = { deliveries: LiveDelivery[]; outside: LiveAgent[]; idle: string[] };

/** Tickets done and in all, for "2/6". */
export function progress(d: Pick<IssueDelivery, "tickets">): { done: number; total: number } {
  const all = d.tickets ?? [];
  return { done: all.filter((t) => t.state === "closed").length, total: all.length };
}

/** What a step's agent is on: "#604 Filter chips · QA + Security", or what it does without a ticket. */
export function stepText(s: Pick<LiveStep, "ticket" | "title" | "what" | "step">): string {
  if (s.ticket === null) return s.what ?? "";
  const on = s.title ? `#${s.ticket} ${s.title}` : `#${s.ticket}`;
  return s.step ? `${on} · ${s.step}` : on;
}

const PAUSED_LINE = { tone: "paused", text: "Paused: Loft sends no wakes until you resume it." };

/** The row right after Pause or Resume, before the server answers: Paused, with nobody on it, or back to running. */
export function swapped<T extends LiveDelivery>(d: T, action: "pause" | "resume"): T {
  if (action === "pause") return { ...d, state: "paused", state_line: PAUSED_LINE, can_pause: false, can_resume: true, steps: [] };
  return { ...d, state: "running", state_line: { tone: "running", text: "Running." }, stall_reason: null, can_pause: true, can_resume: false };
}
