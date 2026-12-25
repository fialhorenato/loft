/** For you, at the top of the Home's Overview: the most urgent Needs you items, in its order, sorted into four groups,
 * each item with one main action taken from its Needs you actions. */
import { itemView, shortTitle, type NeedsYouAction, type NeedsYouItem, type Place } from "./needsYou.ts";

export type Tone = "good" | "warn" | "bad" | "info";

/** The groups, in the order they show, and the Needs you item types each takes. Other types stay on Needs you. */
export const GROUPS: { key: string; label: string; tone: Tone; types: string[] }[] = [
  { key: "merge", label: "Ready to merge", tone: "good", types: ["pr_ready", "delivery_done", "delivery_merge"] },
  { key: "read", label: "Needs a read", tone: "warn", types: ["permission", "task_approval", "comment_approval", "mac_access", "handoff"] },
  { key: "blocked", label: "Blocked", tone: "bad", types: ["task_blocked", "delivery_stalled", "stuck", "task_failed"] },
  { key: "questions", label: "Questions", tone: "info", types: ["question", "grill_round"] },
];

/** How many items For you shows at most. */
export const FOR_YOU_MAX = 5;

export type ForYouGroup = (typeof GROUPS)[number] & { items: NeedsYouItem[] };

/** The group an item type belongs to, or null when For you leaves it out. */
export function groupOf(type: string): (typeof GROUPS)[number] | null {
  return GROUPS.find((g) => g.types.includes(type)) ?? null;
}

/** What For you shows: the first `max` items of the Needs you list (most urgent first) that fall in a group, each group
 * keeping the list's order, groups in `GROUPS` order, and empty groups left out. `gone` are ids already resolved here,
 * left out while the list reloads. */
export function forYou(items: NeedsYouItem[], max = FOR_YOU_MAX, gone: ReadonlySet<string> = new Set()): ForYouGroup[] {
  const picked = items.filter((i) => !gone.has(i.id) && groupOf(i.type)).slice(0, max);
  return GROUPS.map((g) => ({ ...g, items: picked.filter((i) => g.types.includes(i.type)) })).filter((g) => g.items.length > 0);
}

/** An item's main button: a request to send, the reply field to open, or a place to go. */
export type Main =
  | { kind: "call"; action: NeedsYouAction; label: string }
  | { kind: "answer"; action: NeedsYouAction; label: string }
  | { kind: "open"; place: Place; label: string };

/** The actions that act on the item, most decisive first: the first one an item has is its main button. One whose
 *  body carries a `text` (Retry: reopen the issue and send it a comment) opens the reply field instead of sending. */
const CALLS = ["merge", "approve", "resume", "restart", "retry"];
const LABEL: Record<string, string> = { merge: "Merge", approve: "Approve", resume: "Resume", restart: "Restart", retry: "Retry", answer: "Answer", deny: "Deny" };
/** The toast once an action went through. */
const DONE: Record<string, string> = { merge: "Merged.", approve: "Approved.", deny: "Denied.", resume: "Resumed.", restart: "Restarted.", retry: "Sent again.", answer: "Sent." };

export const doneText = (kind: string) => DONE[kind] ?? "Done.";

/** Whether an approval's main button waits: its text is clamped and the user hasn't opened it all yet. */
export const mustRead = (what: string | null, clamped: boolean, shown: boolean) => !!what && clamped && !shown;

/** Why For you couldn't load, after "Couldn't load Needs you: ". A request that never reached the server (fetch's
 *  TypeError: "Failed to fetch", "Load failed") reads as the server not answering; the server's own errors stay. */
export function loadError(e: unknown): string {
  if (e instanceof TypeError) return "the server didn't answer.";
  return e instanceof Error ? e.message : String(e);
}

/** The button beside Approve: Deny, or what declining does when that says more. */
const DENY_LABEL: Record<string, string> = { comment_approval: "Keep in Loft" };

/** Whether an action sends the user's words: its body has a `text` for them. */
const takesWords = (a: NeedsYouAction) => !!a.body && typeof a.body === "object" && "text" in a.body;

/** Whether the server may have cut an item's text (needs_you.rs `clip` ends it with "…", after trimming the spaces
 *  before the cut, so its length says nothing), so its end can't be read here. */
const cut = (text: string) => text.endsWith("…");

/** A row's buttons and where its title leads: the main action, Deny beside an approval, and the item's first place
 * (as Needs you opens it). `what`: when the main button approves (a permission's command, the comment Loft will
 * post, the handoff an agent will run), the item's text, which the row shows before the button: the title and the
 * reason are the agent's own words and can say anything. A text the server cut can't be read whole, so then the
 * main button opens the item instead of approving it. */
export function rowActions(i: NeedsYouItem, host: string): { main: Main | null; deny: { action: NeedsYouAction; label: string } | null; open: Place | null; what: string | null } {
  const view = itemView(i, host);
  const open = view.open[0]?.place ?? null;
  const call = CALLS.map((k) => view.calls.find((a) => a.kind === k)).find(Boolean);
  const no = call?.kind === "approve" ? view.calls.find((a) => a.kind === "deny") : undefined;
  const deny = no ? { action: no, label: DENY_LABEL[i.type] ?? LABEL.deny } : null;
  let main: Main | null = null;
  const approves = call?.kind === "approve" && !!i.text.trim();
  if (approves && cut(i.text)) main = open ? { kind: "open", place: open, label: "Open to approve" } : null;
  else if (call) main = { kind: takesWords(call) ? "answer" : "call", action: call, label: LABEL[call.kind] };
  else if (view.answer) main = { kind: "answer", action: view.answer, label: LABEL.answer };
  else if (open) {
    const group = groupOf(i.type)?.key;
    // A PR goes to GitHub when the item offers it; a question with no reply field (an interview round) opens where it's answered.
    const place = group === "merge" ? (view.open.find((o) => "href" in o.place)?.place ?? open) : open;
    main = { kind: "open", place, label: group === "questions" ? LABEL.answer : group === "merge" ? "Open PR" : "Open" };
  }
  const what = approves ? i.text : null;
  return { main, deny, open, what };
}

/** A row's title and its mono line (project · PR #N · why it waits); the time goes after them. */
export function rowText(i: NeedsYouItem): { title: string; full: string; meta: string[] } {
  const why = i.reason.replace(/\.$/, "");
  const parts = (...p: (string | null)[]) => p.filter((s): s is string => !!s);
  if (i.pr) return { title: i.pr.title, full: i.title, meta: parts(i.project, `PR #${i.pr.number}`, why) };
  const t = shortTitle(i.title, i.project);
  return { title: t.text, full: t.full, meta: parts(t.project, why) };
}
