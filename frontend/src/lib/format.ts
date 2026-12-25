import type { Agent, QuietWindow } from "./api";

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


/** A tool call's short name: Loft's own tools without their `mcp__loft__` prefix, other servers as `server › tool`. */
export function shortToolName(name: string): string {
  if (name.startsWith("mcp__loft__")) return name.slice("mcp__loft__".length);
  return name.replace(/^mcp__/, "").replace("__", " › ");
}

/** The days Settings → Disk takes for how long build output stays untouched before the sweep removes it. */
export const BUILD_OUTPUT_DAYS = { min: 1, max: 365, default: 3 };

/** The days Settings → Disk takes for how long a clone stays untouched before the sweep deletes it, when git says it is safe. */
export const IDLE_CLONE_DAYS = { min: 1, max: 365, default: 7 };

/** The megabytes Settings → Disk takes for when an agent's notes/ + scratch/ get a warning in Needs you. */
export const NOTES_WARN_MB = { min: 1, max: 1_000_000, default: 500 };

/** Why a value typed for the notes/ + scratch/ warning can't be saved, or null when it can: a whole number of MB in range. */
export function notesWarnMbError(mb: number): string | null {
  const { min, max } = NOTES_WARN_MB;
  return Number.isInteger(mb) && mb >= min && mb <= max ? null : `The notes/ + scratch/ warning must be a whole number of MB from ${min} to ${max}`;
}

/** Why a value typed for build output days can't be saved, or null when it can: a whole number in range. */
export function buildOutputDaysError(days: number): string | null {
  return daysError("Build output days", days, BUILD_OUTPUT_DAYS);
}

/** Why a value typed for idle clone days can't be saved, or null when it can, as for build output days. */
export function idleCloneDaysError(days: number): string | null {
  return daysError("Idle clone days", days, IDLE_CLONE_DAYS);
}

function daysError(what: string, days: number, { min, max }: { min: number; max: number }): string | null {
  return Number.isInteger(days) && days >= min && days <= max ? null : `${what} must be a whole number from ${min} to ${max}`;
}

/** "1 day", "3 days". */
export function daysText(n: number): string {
  return n === 1 ? "1 day" : `${n} days`;
}
