import type { CleanItem, CleanLog, GitCheck, MeasuredSizes, WorkspaceSizes } from "./api";
import { fmtBytes } from "./format.ts";
import { relTime } from "./time.ts";

/** Clean: a main clone itself (labelled, opens, at the top) can't be ticked, nor can a blocked item; folders inside one can. */
export function canTick(i: CleanItem, depth: number): boolean {
  return !i.blocked && !(i.opens && depth === 0 && !!i.label);
}

/** `s` without control characters, so a name stays on its one line (Clean's `# <agent>` in Copy commands). */
export function oneLine(s: string): string {
  return s.replace(/[\u0000-\u001f\u007f-\u009f]/g, "");
}

/** Clean: whether a row gets a Check button (a clone or worktree at the top of a workspace). */
export function canCheck(i: CleanItem, depth: number): boolean {
  return depth === 0 && (i.kind === "clone" || i.kind === "worktree");
}

/** Clean: what a Check found, after its sign: "✅ Clean, all pushed: safe to delete" or "⚠️ 2 commits not pushed (main) · …". */
export function gitCheckText(c: GitCheck): string {
  return `${c.state === "safe" ? "✅" : c.state === "unsafe" ? "⚠️" : "❔"} ${c.lines.join(" · ")}`;
}

/** Clean: the preview locks a clone ("Checking git…", `to_check`) until it is checked, for a client that doesn't check;
 * this page does, row by row, so it takes the lock off and `selectable` waits for a safe check instead. */
export function unlockToCheck(items: CleanItem[]): CleanItem[] {
  return items.map((i) => (i.to_check ? { ...i, blocked: "" } : i));
}

/** Clean: a log line, past tense like its header: "Removed /path (2.2 GB)" or "failed /path: why". */
export function cleanLineText(l: CleanLog["lines"][number]): string {
  if (l.done) return l.error ? `failed: ${l.done} ${l.rel}: ${l.error}` : `${l.done} ${l.rel}${l.bytes ? ` (${fmtBytes(l.bytes)})` : ""}`;
  return l.error ? `failed ${l.path}: ${l.error}` : `Removed ${l.path} (${fmtBytes(l.bytes)})`;
}

/** The log on screen, updated by `l` only when `l` is the same kind of run: a sweep's log never replaces the user's
 *  clean's, nor the other way round. */
export function followLog(cur: CleanLog | null, l: CleanLog): CleanLog | null {
  return cur && !!cur.sweep === !!l.sweep ? l : cur;
}

/** The user's own clean from Clean, not a sweep. */
export function userClean(l: Pick<CleanLog, "what">): boolean {
  return l.what === "Clean" || l.what === "Clean all";
}

/** What a running clean or sweep did last, and the counts it was read at. */
export type CleanNow = { lines: number; skipped: number; text: string };

/** The running log's latest step, for its run line: whichever list grew since `prev`, else what `prev` said. The
 *  first read takes the last removal: a sweep starts with its plan's skips all at once. */
export function cleanNow(log: Pick<CleanLog, "lines" | "skipped">, prev: CleanNow | null): CleanNow {
  const at = { lines: log.lines.length, skipped: log.skipped.length };
  const line = log.lines.at(-1);
  const skip = log.skipped.at(-1);
  let text = prev?.text ?? "";
  if (prev && at.skipped > prev.skipped && skip) text = `Skipped ${oneLine(skip.rel || skip.agent)}`;
  if ((!prev || at.lines > prev.lines) && line) text = cleanLineText(line);
  return { ...at, text: text || "Checking…" };
}

/** Clean's table: what the Status column says about an item ("Working", "Kept: main clone of loft", "Deletable"),
 * and whether it is locked (can't be ticked). */
export function cleanStatus(i: CleanItem, depth: number): { text: string; locked: boolean } {
  if (i.blocked && i.doubt) return { text: `❔ ${i.blocked}`, locked: true };
  if (i.blocked) return { text: i.blocked === "Working" ? "Working" : `Locked: ${i.blocked}`, locked: true };
  if (!canTick(i, depth)) return { text: `Kept: ${i.label}`, locked: true };
  return { text: "Deletable", locked: false };
}

/** Clean's Status once git is known: a clone or worktree is "Deletable · checked" only after a clean Check; it says
 * "Checking git…" while the check runs, what the check found when it isn't safe (after ❔ when it can't tell), and "Check git first" before any. Locked items and plain folders keep `cleanStatus`. */
export function cleanState(i: CleanItem, depth: number, check?: GitCheck | null): { text: string; locked: boolean } {
  const s = cleanStatus(i, depth);
  if (s.locked || !canCheck(i, depth)) return s;
  if (check === null) return { text: "Checking git…", locked: false };
  if (!check) return { text: "Check git first", locked: false };
  return { text: check.state === "safe" ? "Deletable · checked" : `${check.state === "unknown" ? "❔ " : ""}${check.lines.join(" · ")}`, locked: false };
}

/** A clone a Check found safe is deletable, even a main clone: its "main clone of X" label, which keeps it from being
 * ticked, goes (the agent clones it again). The API does the same for a client that doesn't defer the check. */
export function afterSafeCheck(i: CleanItem, check?: GitCheck | null): CleanItem {
  return canCheck(i, 0) && check?.state === "safe" && i.label ? { ...i, label: "" } : i;
}

/** Whether a finished Check unticks its row: only a result that isn't safe does. A safe one leaves the tick as the user
 * left it (a tick made while other checks still ran must not be reset by a later result). */
export function unticksAfter(c: GitCheck): boolean {
  return c.state !== "safe";
}

/** Clean's Status colour: good only when deletable (a clone once found safe); locked is warn, and a clone not yet
 * found safe (checking, unsafe, unknown) is neutral. */
export function statusTone(i: CleanItem, locked: boolean, check?: GitCheck | null): "warn" | "neutral" | "good" {
  if (locked) return "warn";
  return canCheck(i, 0) && check?.state !== "safe" ? "neutral" : "good";
}

/** Clean's select all: the visible rows that may be ticked (not locked, and a clone only once checked safe). */
export function selectable(items: CleanItem[], checks: Map<string, GitCheck | null>): CleanItem[] {
  return items.filter((i) => !cleanStatus(i, 0).locked && tickable(i, checks.get(i.path)));
}

/** Clean's starting ticks: what the API marks ticked (test output, closed scratch) and the table may tick. A clone
 * isn't, whatever the API says, until a Check git finds it safe. */
export function initialTicks(items: CleanItem[]): Set<string> {
  return new Set(items.filter((i) => i.ticked && !cleanStatus(i, 0).locked && !canCheck(i, 0)).map((i) => i.path));
}

/** Clean's Delete anyway: the ignored files that alone keep a clone or worktree (per its row's Check when that ran,
 * else the listing's), which the confirmation lists; empty when anything else keeps it, or nothing does. */
export function anywayFiles(i: CleanItem, depth: number, check?: GitCheck | null): string[] {
  if (!canCheck(i, depth) || i.blocked === "Working" || check === null) return [];
  if (check) return check.state === "safe" ? [] : (check.ignored ?? []);
  return i.blocked ? i.ignored : [];
}

/** Whether a clone's checkbox can be used: only once its Check found it safe (not while it runs, not when unsafe). */
export function tickable(i: CleanItem, check?: GitCheck | null): boolean {
  return !canCheck(i, 0) || check?.state === "safe";
}

/** What Delete selected removes: the ticked rows the table shows, and the folders opened inside them. A row the
 * filters hide is never removed unseen, even if a late Check ticked it. */
export function chosenRows(shown: CleanItem[], inside: Map<string, CleanItem[] | null>, ticked: Set<string>): CleanItem[] {
  return shown.flatMap((i) => [i, ...(inside.get(i.path) ?? [])]).filter((i) => ticked.has(i.path));
}

/** Clean's one status line, top right: "Measuring 8 workspaces…" until the table is there (`workspaces` null while
 * their number isn't known yet), then "Checking git on 3 of 5 clones" while git checks run, then nothing. */
export function cleanProgress(measuring: boolean, workspaces: number | null, git: { done: number; total: number } | null): string {
  if (measuring) return workspaces === null ? "Measuring workspaces…" : `Measuring ${workspaces} workspace${workspaces === 1 ? "" : "s"}…`;
  if (!git || git.done >= git.total) return "";
  return `Checking git on ${Math.min(git.done + 1, git.total)} of ${git.total} clone${git.total === 1 ? "" : "s"}`;
}

/** How old the sizes shown are, e.g. "Sizes measured 5m ago · measuring again…". */
export function sizesAge(m: MeasuredSizes | null): string {
  if (!m) return "";
  return `Sizes measured ${relTime(m.measured_at ?? new Date())}${m.measuring ? " · measuring again…" : ""}`;
}

/** `items` with the sizes and last changes of `fresh`, by path: the rows, their ticks and checks stay. Display only:
 * the server measures each ticked item again before it removes it, whatever the table showed. */
export function withSizes(items: CleanItem[], fresh: CleanItem[]): CleanItem[] {
  const by = new Map(fresh.map((i) => [i.path, i]));
  return items.map((i) => {
    const f = by.get(i.path);
    return f ? { ...i, bytes: f.bytes, changed: f.changed } : i;
  });
}

/** Runs `fn` over `xs`, at most `limit` at a time; `onDone(n)` after each finishes. `fn` must not throw. */
export async function inBatches<T>(xs: T[], limit: number, fn: (x: T) => Promise<void>, onDone: (n: number) => void = () => {}): Promise<void> {
  let next = 0;
  let done = 0;
  const worker = async () => {
    while (next < xs.length) {
      await fn(xs[next++]);
      onDone(++done);
    }
  };
  await Promise.all(Array.from({ length: Math.min(limit, xs.length) }, worker));
}

/** Clean's Type column: a clone says "git clone", build output says "build output", a spec's mockups "spec mockups", an
 * agent's entry in Xcode's DerivedData "Xcode DerivedData". */
export function cleanType(i: CleanItem): string {
  return i.kind === "clone" ? "git clone" : i.kind === "build" ? "build output" : i.kind === "mockups" ? "spec mockups" : i.kind === "derived" ? "Xcode DerivedData" : i.kind;
}

/** Clean's owner of a row: the agent's name, "Loft" for what no agent owns (spec mockups, `agent` empty), or a
 * deleted agent's short id. */
export function cleanOwner(agents: { id: string; name: string }[] | undefined, id: string): string {
  if (!id) return "Loft";
  return agents?.find((a) => a.id === id)?.name ?? `Deleted agent ${id.slice(0, 8)}`;
}

export type CleanSort = { by: "size" | "agent" | "changed"; desc: boolean };

/** Clean's table order: by size, agent name or last change; ties go biggest first, then by name. */
export function sortClean(items: CleanItem[], sort: CleanSort, agentName: (id: string) => string): CleanItem[] {
  const key = (i: CleanItem) => (sort.by === "size" ? i.bytes : sort.by === "changed" ? new Date(i.changed).getTime() || 0 : agentName(i.agent).toLowerCase());
  const dir = sort.desc ? -1 : 1;
  return [...items].sort((a, b) => {
    const ka = key(a);
    const kb = key(b);
    return (ka < kb ? -dir : ka > kb ? dir : 0) || b.bytes - a.bytes || a.name.localeCompare(b.name);
  });
}

/** A locked reason is the git check's lines joined with " · ": the first one, and how many more there are. */
export function reasonLines(blocked: string): string[] {
  return blocked.split(" · ").filter(Boolean);
}

export type CleanFilter = { agent: string; type: string; deletable: boolean };

/** The Agent filter's value for rows no agent owns (Loft's, like a spec's mockups): "" already means all agents, and no
 * agent id starts with a colon. */
export const CLEAN_LOFT = ":loft";

/** A row's value in the Agent filter: its agent, or CLEAN_LOFT when no agent owns it. */
export function cleanFilterAgent(id: string): string {
  return id || CLEAN_LOFT;
}

/** The Clean table's filters: one agent (CLEAN_LOFT for Loft's own rows), one type ("" is all), and only what can be ticked. */
export function filterClean(items: CleanItem[], f: CleanFilter): CleanItem[] {
  return items.filter((i) => (!f.agent || cleanFilterAgent(i.agent) === f.agent) && (!f.type || cleanType(i) === f.type) && (!f.deletable || !cleanStatus(i, 0).locked));
}

/** Clean: the agents whose notes/ + scratch/ are past Settings → Disk's warning, with what they take. */
export function notesOver(sizes: WorkspaceSizes | null): Map<string, number> {
  if (!sizes) return new Map();
  return new Map(sizes.agents.filter((a) => a.notes_bytes > sizes.notes_warn_bytes).map((a) => [a.id, a.notes_bytes]));
}

/** Clean: what the line above an agent past the warning says. */
export function notesWarnText(name: string, bytes: number, warnBytes: number): string {
  return `${name}: notes/ + scratch/ take ${fmtBytes(bytes)}, over the ${fmtBytes(warnBytes)} warning in Settings → Disk. Nothing is deleted for it: tick what to delete.`;
}

/** Clean: whether a row is the notes/ or a scratch/ entry (listed one by one, `scratch/412`) of an agent past the
 * warning, shown highlighted. */
export function notesHighlight(i: CleanItem, depth: number, over: Map<string, number>): boolean {
  return depth === 0 && over.has(i.agent) && (i.rel === "notes" || i.rel === "scratch" || i.rel.startsWith("scratch/"));
}

/** Clean's filters on opening: the agent `?agent=<id>` names (Needs you links there for an agent past the warning), else all. */
export function initialFilter(search: string): CleanFilter {
  return { agent: new URLSearchParams(search).get("agent") ?? "", type: "", deletable: false };
}
