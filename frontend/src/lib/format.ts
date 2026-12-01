import type { Agent, CleanItem, CleanLog, GitCheck, QuietWindow } from "./api";

export function fmtNum(n: number): string {
  if (n >= 10000) return `${(n / 1000).toFixed(0)}k`;
  if (n >= 1000) return `${(n / 1000).toFixed(1)}k`;
  return String(n);
}

/** Disk size in decimal units, like Finder: 980 KB, 4.2 MB, 12 GB. */
export function fmtBytes(n: number): string {
  const units = ["bytes", "KB", "MB", "GB", "TB"];
  let i = 0;
  while (n >= 1000 && i < units.length - 1) { n /= 1000; i++; }
  return i === 0 ? `${n} bytes` : `${n < 10 ? n.toFixed(1) : Math.round(n)} ${units[i]}`;
}

export function fmtInterval(min: number): string {
  if (!min) return "manual";
  if (min % 1440 === 0) return `every ${min / 1440}d`;
  if (min % 60 === 0) return `every ${min / 60}h`;
  return `every ${min}m`;
}

export const DAYS = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

/** "Mon–Fri", "Sat, Sun", "Mon, Wed–Fri"; "Every day" for all seven. */
export function fmtDays(days: number[]): string {
  if (new Set(days).size === 7) return "Every day";
  const parts: string[] = [];
  for (let i = 0; i < days.length; ) {
    let j = i;
    while (j + 1 < days.length && days[j + 1] === days[j] + 1) j++;
    parts.push(j === i ? DAYS[days[i]] : j === i + 1 ? `${DAYS[days[i]]}, ${DAYS[days[j]]}` : `${DAYS[days[i]]}–${DAYS[days[j]]}`);
    i = j + 1;
  }
  return parts.join(", ");
}

/** "Works Mon–Fri 09:00–17:00; Sat, Sun all day", or "Never wakes on its own" when no window has a day. */
export function fmtQuiet(windows: QuietWindow[]): string {
  const days = windows.filter((w) => w.days.length > 0);
  if (!days.length) return "Never wakes on its own";
  return "Works " + days.map((w) => `${fmtDays(w.days).replace("Every day", "every day")} ${w.start === w.end ? "all day" : `${w.start}–${w.end}`}`).join("; ");
}

/** The interval, marked custom when working hours shape it. */
export function fmtSchedule(a: Pick<Agent, "interval_minutes" | "quiet_hours">): string {
  return a.interval_minutes && a.quiet_hours?.length ? `${fmtInterval(a.interval_minutes)} · custom` : fmtInterval(a.interval_minutes);
}

const toMin = (t: string) => Number(t.slice(0, 2)) * 60 + Number(t.slice(3, 5));

/** Whether `minute` (since midnight) on `day` falls in a working window. Mirrors backend/src/schedule.rs. */
export function inWindow(windows: QuietWindow[], day: number, minute: number): boolean {
  return windows.some((w) => {
    const s = toMin(w.start), e = toMin(w.end);
    if (e > s) return w.days.includes(day) && minute >= s && minute < e;
    // Past midnight (or all day): the rest of its start day, then the next morning.
    return (w.days.includes(day) && minute >= s) || (w.days.includes((day + 6) % 7) && minute < e);
  });
}

export function cx(...c: (string | false | null | undefined)[]) {
  return c.filter(Boolean).join(" ");
}

/** Clean: a main clone itself (labelled, opens, at the top) can't be ticked, nor can a blocked item; folders inside one can. */
export function canTick(i: CleanItem, depth: number): boolean {
  return !i.blocked && !(i.opens && depth === 0 && !!i.label);
}

/** Clean: the `rm -rf` shown under an item; none when it can't be removed. */
export function shownCommand(i: CleanItem, depth: number): string {
  return canTick(i, depth) ? i.command : "";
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
export function afterCheck(i: CleanItem, check?: GitCheck | null): CleanItem {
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

/** Clean's Type column: a clone says "git clone", build output says "build output". */
export function cleanType(i: CleanItem): string {
  return i.kind === "clone" ? "git clone" : i.kind === "build" ? "build output" : i.kind;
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

/** The Clean table's filters: one agent, one type ("" is all), and only what can be ticked. */
export function filterClean(items: CleanItem[], f: CleanFilter): CleanItem[] {
  return items.filter((i) => (!f.agent || i.agent === f.agent) && (!f.type || cleanType(i) === f.type) && (!f.deletable || !cleanStatus(i, 0).locked));
}

/** A tool call's short name: Loft's own tools without their `mcp__loft__` prefix, other servers as `server › tool`. */
export function shortToolName(name: string): string {
  if (name.startsWith("mcp__loft__")) return name.slice("mcp__loft__".length);
  return name.replace(/^mcp__/, "").replace("__", " › ");
}
