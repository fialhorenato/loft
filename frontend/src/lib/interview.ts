import type { GrillSession } from "./api";

/** The full-screen interview of an agent's open grill: a modal over its chat, kept in the URL. */
export const interviewPath = (agentId: string) => `/agents/${agentId}?interview=1`;

/** Whether the chat's URL opens the interview modal. */
export const interviewOpen = (search: string) => new URLSearchParams(search).get("interview") === "1";

export const STOPPED_GRACE_MS = 10_000;

/** What the full-screen interview shows: the open round's questions, a wait for the next one, or no interview. */
export function interviewShows(s: GrillSession | null): "round" | "waiting" | "none" {
  if (!s || s.state === "ended") return "none";
  return s.round != null && !s.waiting && (s.questions ?? []).length > 0 ? "round" : "waiting";
}

/** Where the open round is: its first unanswered question (1-based `n` of `total`), or null when every one has an answer. */
export function nextQuestion(s: GrillSession | null): { n: number; total: number; id: string } | null {
  const qs = interviewShows(s) === "round" ? (s!.questions ?? []) : [];
  const i = qs.findIndex((q) => q.state === "open");
  return i < 0 ? null : { n: i + 1, total: qs.length, id: qs[i].id };
}

/** The attribute that marks an open round's question card, so the round bar can find it. */
export const questionAnchor = (session: string, round: number, question: string) => `${session}:${round}:${question}`;

/**
 * While the agent prepares a round (the first, or the next after one was sent): `live` while its run goes on, `paused`
 * when the user paused the interview, `stopped` when the run ended without the round, so the wait never spins forever.
 * Null when no round is being prepared. The agent's run is reported a moment after the round is sent, so for
 * `STOPPED_GRACE_MS` after the session's last change a wait without a run still counts as live.
 */
export function roundWait(s: GrillSession, running: boolean, now: number): { kind: "live" | "paused" | "stopped"; text: string } | null {
  if (s.state === "ended" || (s.round != null && !s.waiting)) return null;
  const next = s.round == null ? "the first round" : `round ${s.round + 1}`;
  if (s.state === "paused") return { kind: "paused", text: `Paused · Preparing ${next}` };
  if (!running && now - Date.parse(s.updated_at) > STOPPED_GRACE_MS) return { kind: "stopped", text: `Stopped before ${next}` };
  return { kind: "live", text: `Preparing ${next}…` };
}

type Styled = { style: { overscrollBehaviorY: string } };

/**
 * While the interview modal is open, the page under it doesn't overscroll: no Safari bounce dragging the modal down and
 * no pull-to-refresh at the top of its list. Returns what puts the page's own setting back when it closes.
 */
export function stopPageOverscroll(doc: { documentElement: Styled; body: Styled }): () => void {
  const els = [doc.documentElement, doc.body];
  const before = els.map((e) => e.style.overscrollBehaviorY);
  for (const e of els) e.style.overscrollBehaviorY = "none";
  return () => els.forEach((e, i) => (e.style.overscrollBehaviorY = before[i]));
}

/**
 * The answer field to go to from `from` (the field just left), a `step` of 1 (next) or -1 (previous) in `fields` (the
 * round's answers, then its Round note). From somewhere else, the first or the last field; past either end, `from`
 * itself, so focus stays put. Null with no fields.
 */
export function hopTo<T>(fields: T[], from: T | null, step: 1 | -1): T | null {
  const at = from == null ? -1 : fields.indexOf(from);
  if (at < 0) return (step > 0 ? fields[0] : fields.at(-1)) ?? null;
  return fields[at + step] ?? fields[at];
}
