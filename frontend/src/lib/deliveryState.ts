import type { IssueDelivery } from "./api";
import { fmtDuration } from "./time.ts";

/** The tone of a Delivery card's state line: running, waiting for CI, stalled, paused, needs you, final review or done. */
export type DeliveryTone = "running" | "ci" | "stalled" | "paused" | "needs_you" | "final" | "done";

const TONES: DeliveryTone[] = ["running", "ci", "stalled", "paused", "needs_you", "final", "done"];

/** Why a Delivery stalled, as the card says it (only for an older server that sends no `state_line`). */
function stallWhy(reason: string | null | undefined): string {
  switch (reason) {
    case "usage_limit":
      return "the plan's usage limit was reached";
    case "api_error":
      return "the Claude API failed (overloaded, 529 or a server error) while the run Loft woke for its step was working";
    case "run_failed":
      return "the run Loft woke for its step failed";
    case "restart":
      return "its run was lost when Loft restarted";
    default:
      return "the run Loft woke for its step ended without its call";
  }
}

/** A Delivery card's state line, or null before it started: the server's `state_line` as is (a tone it names
 *  that this build doesn't know shows as running). Waiting for CI adds how long since the server's `ci_since`
 *  (its earliest ticket waiting, at `now`), and links to the Checks tab on GitHub; stalled by a Billing block, it links
 *  to the owner's billing page. An older server sends none, so it's worded here:
 *  waiting for the user (a ticket after too many changes rounds, or the final review) wins over running. */
export function deliveryStateLine(
  d: Pick<IssueDelivery, "state" | "started" | "stall_reason" | "needs_human" | "state_line" | "checks_url" | "ci_since" | "billing_url"> | null,
  now = Date.now(),
): { tone: DeliveryTone; text: string; href?: string } | null {
  if (!d || !d.started) return null;
  if (d.state_line !== undefined) {
    if (!d.state_line) return null;
    const tone = TONES.find((t) => t === d.state_line?.tone) ?? "running";
    if (tone === "stalled" && d.billing_url) return { tone, text: d.state_line.text, href: d.billing_url };
    if (tone !== "ci") return { tone, text: d.state_line.text };
    const since = d.ci_since ? Date.parse(d.ci_since) : NaN;
    return { tone, text: Number.isNaN(since) ? d.state_line.text : `${d.state_line.text} · ${fmtDuration(now - since)}`, ...(d.checks_url ? { href: d.checks_url } : {}) };
  }
  switch (d.state) {
    case "stalled":
      return { tone: "stalled", text: `Stalled: ${stallWhy(d.stall_reason)}.` };
    case "paused":
      return { tone: "paused", text: "Paused: Loft sends no wakes until you resume it." };
    case "needs_human":
      return { tone: "needs_you", text: "Needs you: too many rounds of changes in the final review." };
    case "final_review":
      return { tone: "final", text: "Final review: the Code reviewer is reviewing the whole PR." };
    case "final_fixes":
      return { tone: "final", text: "Final review: the Dev is fixing what the Code reviewer found." };
    case "ready":
    case "settled":
    case "merged":
      return { tone: "done", text: "Done: every review passed." };
  }
  if (d.needs_human) return { tone: "needs_you", text: "Needs you: a ticket had too many rounds of changes." };
  return { tone: "running", text: "Running." };
}

/** The buttons a started Delivery's card shows, each only when the server says it applies: Pause while it runs
 *  (final review included), Resume when it's stalled or paused, or a ticket or final review waits for the user,
 *  and Reopen delivery when it's done and tickets published since are open. */
export function deliveryButtons(d: Pick<IssueDelivery, "started" | "can_pause" | "can_resume" | "can_reopen"> | null): { pause: boolean; resume: boolean; reopen: boolean } {
  const started = !!d?.started;
  return { pause: started && !!d?.can_pause, resume: started && !!d?.can_resume, reopen: started && !!d?.can_reopen };
}

/** The title a started Delivery's card shows for each tone. */
export const TONE_TITLE: Record<DeliveryTone, string> = {
  running: "Running",
  ci: "Waiting for CI",
  stalled: "Stalled",
  paused: "Paused",
  needs_you: "Needs you",
  final: "Final review",
  done: "Done",
};

/** The labels the state line starts with, which the card's title already says. */
const LEADS = ["Done, but ", "Running. ", "Running.", "Stalled: ", "Paused: ", "Needs you: ", "Final review: ", "Final round: ", "Done: "];

/** A started Delivery card's header: the tone, its title ("CI queued, not started" keeps its own) and the reason
 *  under it, which is the state line without its leading label, sentence-cased. Waiting for CI has none: its time
 *  goes beside the title and the rows say which tickets (on the ready spec PR it says so). */
export function deliveryHeader(line: { tone: DeliveryTone; text: string }): { title: string; reason: string } {
  const title = line.tone === "ci" && line.text.startsWith("CI queued, not started") ? "CI queued, not started" : TONE_TITLE[line.tone];
  if (line.tone === "ci") {
    // Waiting on the ready spec PR says so; waiting on tickets doesn't (the rows name them).
    const ready = line.text.match(/ on the ready [^·]*/);
    return { title, reason: ready ? `On${ready[0].slice(3).trimEnd()}` : "" };
  }
  const lead = LEADS.find((l) => line.text.startsWith(l));
  const rest = lead ? line.text.slice(lead.length).trim() : line.text;
  return { title, reason: rest.charAt(0).toUpperCase() + rest.slice(1) };
}

/** How long a Delivery has waited for CI, from the server's `ci_since`, or null when it doesn't say. */
export function ciWait(d: Pick<IssueDelivery, "ci_since"> | null, now = Date.now()): string | null {
  const since = d?.ci_since ? Date.parse(d.ci_since) : NaN;
  return Number.isNaN(since) ? null : fmtDuration(now - since);
}

/** An action's answer split at its first sentence: the card shows that, and the rest behind More. */
export function firstSentence(text: string): { head: string; rest: string } {
  const end = /[.!?]\s/g;
  for (let m = end.exec(text); m; m = end.exec(text)) {
    if (/\b(e\.g|i\.e|etc|vs|approx)$/i.test(text.slice(0, m.index))) continue;
    return { head: text.slice(0, m.index + 1), rest: text.slice(m.index + 2).trim() };
  }
  return { head: text, rest: "" };
}

type Ticket = NonNullable<IssueDelivery["tickets"]>[number];

/** A segment of the progress bar: done, in play, waiting for CI, needs you, or still to do (open, built elsewhere). */
export type Segment = "done" | "active" | "ci" | "you" | "todo";

/** One segment per ticket, in ticket order. */
export function barSegments(d: Pick<IssueDelivery, "tickets" | "waiting_on_you"> | null): Segment[] {
  return (d?.tickets ?? []).map((t) => {
    if (t.state === "closed") return "done";
    if (t.state === "needs_human" || d?.waiting_on_you?.includes(t.number)) return "you";
    if (t.waiting_for_ci) return "ci";
    if (["started", "review", "changes", "closing"].includes(t.state)) return "active";
    return "todo";
  });
}

/** Who has a ticket in play: its agent, GitHub's checks, the user, or the Lead handing it out. */
export type Who = { kind: "agent"; id: string; name: string } | { kind: "ci" } | { kind: "you" } | { kind: "lead" } | null;

/** The card's rows: only the tickets in play, in ticket order, each with who has it. Done, not yet started and
 *  skipped tickets have no row: the bar counts them. */
export function ticketRows(d: Pick<IssueDelivery, "tickets" | "waiting_for_lead" | "waiting_on_you"> | null): { ticket: Ticket; who: Who; lead: boolean }[] {
  return (d?.tickets ?? []).flatMap((t) => {
    const you = t.state === "needs_human" || !!d?.waiting_on_you?.includes(t.number);
    const lead = t.state === "open" && !!d?.waiting_for_lead?.includes(t.number);
    const inPlay = ["started", "review", "changes", "closing"].includes(t.state) || !!t.waiting_for_ci;
    if (!you && !lead && !inPlay) return [];
    const who: Who = t.waiting_for_ci ? { kind: "ci" } : you ? { kind: "you" } : lead ? { kind: "lead" } : t.agent_id ? { kind: "agent", id: t.agent_id, name: t.agent_name ?? "An agent" } : null;
    return [{ ticket: t, who, lead }];
  });
}

/** The minutes on the card's meta line ("9 min of Actions"), with what they used up of the Billing account's Included usage as its tooltip when macOS or
 *  Windows jobs weigh more; null when the server sends none. */
export function actionsMinutes(d: Pick<IssueDelivery, "started" | "actions_minutes" | "actions_weighted"> | null): { text: string; title?: string } | null {
  if (!d?.started || typeof d.actions_minutes !== "number") return null;
  const weighted = typeof d.actions_weighted === "number" && d.actions_weighted > d.actions_minutes ? d.actions_weighted : null;
  return { text: `${d.actions_minutes} min of Actions`, ...(weighted !== null ? { title: `${weighted} of the Included usage (macOS and Windows jobs count by their runner's price)` } : {}) };
}

/** A warning's text split into prose and `code` spans; a span that is YAML (has `: ` or `{`) is a block of its own,
 *  and the full stop after one is dropped. */
export function codeParts(text: string): { kind: "text" | "code" | "block"; text: string }[] {
  const parts = text.split("`").map((part, i) => ({ kind: i % 2 ? (/: |\{/.test(part) ? "block" : "code") : "text", text: part }) as const);
  return parts.filter((p, i) => p.text.trim() !== "" && !(p.text.trim() === "." && parts[i - 1]?.kind === "block"));
}
