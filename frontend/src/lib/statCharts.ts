/** The Stats tab's charts under the KPIs: what the team worked on, commits per week, velocity, and runs and cost by
 *  agent, assembled from `GET /api/stats/weeks`. */
import type { WeekStats } from "./weekStats";

/** `{colors.chart-1}` to `{colors.chart-5}`, in that fixed order; the sixth and later fold into `{colors.chart-other}`. */
export const CHART_COLORS = ["var(--color-chart-1)", "var(--color-chart-2)", "var(--color-chart-3)", "var(--color-chart-4)", "var(--color-chart-5)"];
export const OTHER_COLOR = "var(--color-chart-other)";

/** Weeks in Commits per week and Runs and cost by agent. */
export const WEEKS_SHOWN = 9;
/** Points on the Velocity chart: the last 7 days or the last 7 weeks. */
export const VELOCITY_POINTS = 7;

/** One coloured series: an entity, or "Other" summing every entity after the fifth (`keys` holds what it sums). */
export type Series = { key: string; label: string; color: string; keys: string[] };

/** A point on the x axis: its axis label, its tooltip title, and whether it's still running (this week so far). */
export type Point = { label: string; title: string; partial: boolean };

/** `values[point][series]`, in `series` order. */
export type Chart = { series: Series[]; points: Point[]; values: number[][] };

export type SharePart = { series: Series; value: number; pct: number };
/** This week's commits by project: the parts with any commits, their percentages adding up to 100. */
export type Share = { total: number; parts: SharePart[] };

export type VelocityMode = "days" | "weeks";
export type AgentMode = "runs" | "cost";

const sum = (v: number[]) => v.reduce((a, b) => a + b, 0);

/**
 * Up to five entities with something in the last `n` points of `sources`, then "Other" for the rest. They rank by the
 * first source's total, then the next one's, then by label, so an entity's colour comes from where it ranks over the
 * whole window and stays the same in every chart drawn from the same series.
 */
export function rankSeries(sources: Record<string, number[]>[], n: number, label: (key: string) => string = (k) => k): Series[] {
  const keys = [...new Set(sources.flatMap((s) => Object.keys(s)))];
  const ranked = keys
    .map((key) => ({ key, label: label(key), totals: sources.map((s) => sum((s[key] ?? []).slice(-n))) }))
    .filter((e) => e.totals.some((t) => t > 0))
    .sort((a, b) => {
      for (let i = 0; i < a.totals.length; i++) if (a.totals[i] !== b.totals[i]) return b.totals[i] - a.totals[i];
      return a.label.localeCompare(b.label);
    });
  const out: Series[] = ranked.slice(0, CHART_COLORS.length).map((e, i) => ({ key: e.key, label: e.label, color: CHART_COLORS[i], keys: [e.key] }));
  const rest = ranked.slice(CHART_COLORS.length);
  if (rest.length) out.push({ key: "\0other", label: "Other", color: OTHER_COLOR, keys: rest.map((e) => e.key) });
  return out;
}

/** The last `n` points of `by`, each split into `series`. */
export function columns(by: Record<string, number[]>, series: Series[], n: number): number[][] {
  const len = Math.max(0, ...Object.values(by).map((v) => v.length));
  const from = Math.max(0, len - n);
  return Array.from({ length: Math.min(n, len) }, (_, p) => series.map((s) => sum(s.keys.map((k) => by[k]?.[from + p] ?? 0))));
}

/** The projects, ranked by their commits over the weeks Commits per week shows: Commits per week, the share bar and
 *  Velocity all colour a project the same. */
export function projectSeries(s: WeekStats): Series[] {
  return rankSeries([s.commits.by], WEEKS_SHOWN);
}

/** The agents, ranked by their runs over the weeks shown (then by cost): Runs and Cost colour an agent the same. */
export function agentSeries(s: WeekStats): Series[] {
  const names = new Map(s.agents.map((a) => [a.id, a.name ?? a.id]));
  return rankSeries([s.runs.by, s.cost_usd.by], WEEKS_SHOWN, (id) => names.get(id) ?? id);
}

/** Dates here hold the server's local day in their UTC fields (see `serverDay`), so they format in UTC. */
const monthDay = (d: Date) => d.toLocaleDateString("en-US", { month: "short", day: "numeric", timeZone: "UTC" });

/** The day written at the start of the server's `2026-11-27` or RFC 3339 string, whatever the browser's time zone. */
function serverDay(s: string): Date {
  const [y, m, d] = s.slice(0, 10).split("-").map(Number);
  return new Date(Date.UTC(y, m - 1, d));
}

/** The last `n` week starts as points: "Oct 5" / "Week of Oct 5", and this week "so far" / "This week so far". */
export function weekPoints(starts: string[], n: number): Point[] {
  return starts.slice(-n).map((iso, i, all) =>
    i === all.length - 1 ? { label: "so far", title: "This week so far", partial: true } : { label: monthDay(serverDay(iso)), title: `Week of ${monthDay(serverDay(iso))}`, partial: false },
  );
}

/** The last `n` days as points: "Fri" / "Fri, Nov 27", and the last one "Today". */
export function dayPoints(days: string[], n: number): Point[] {
  return days.slice(-n).map((ymd, i, all) => {
    const d = serverDay(ymd);
    const label = d.toLocaleDateString("en-US", { weekday: "short", timeZone: "UTC" });
    return { label, title: i === all.length - 1 ? `Today, ${monthDay(d)}` : `${label}, ${monthDay(d)}`, partial: i === all.length - 1 };
  });
}

/** Commits per week: 9 weeks stacked by project, this week marked as partial. */
export function commitsPerWeek(s: WeekStats, series = projectSeries(s)): Chart {
  return { series, points: weekPoints(s.weeks, WEEKS_SHOWN), values: columns(s.commits.by, series, WEEKS_SHOWN) };
}

/** Velocity: one line per project (no "Other" line), commits per day over the last 7 days or per week over the last 7
 *  weeks. */
export function velocity(s: WeekStats, mode: VelocityMode, series = projectSeries(s)): Chart {
  const lines = series.filter((x) => x.color !== OTHER_COLOR);
  return mode === "days"
    ? { series: lines, points: dayPoints(s.daily.days, VELOCITY_POINTS), values: columns(s.daily.by, lines, VELOCITY_POINTS) }
    : { series: lines, points: weekPoints(s.weeks, VELOCITY_POINTS), values: columns(s.commits.by, lines, VELOCITY_POINTS) };
}

/** Runs and cost by agent: 9 weeks stacked by agent, of runs or of estimated cost (USD). */
export function agentWeeks(s: WeekStats, mode: AgentMode, series = agentSeries(s)): Chart {
  return { series, points: weekPoints(s.weeks, WEEKS_SHOWN), values: columns(mode === "runs" ? s.runs.by : s.cost_usd.by, series, WEEKS_SHOWN) };
}

/** Whole percentages of `values` that add up to 100 (largest remainder first); all zeros when the total is 0. */
export function percentages(values: number[]): number[] {
  const total = sum(values);
  if (total <= 0) return values.map(() => 0);
  const exact = values.map((v) => (v / total) * 100);
  const out = exact.map(Math.floor);
  const order = exact.map((e, i) => [e - Math.floor(e), i] as const).sort((a, b) => b[0] - a[0] || a[1] - b[1]);
  const missing = 100 - sum(out);
  for (let k = 0; k < missing; k++) out[order[k][1]]++;
  return out;
}

/** What the team worked on: this week's commits by project, in series order, leaving out projects with none. */
export function teamShare(s: WeekStats, series = projectSeries(s)): Share {
  const week = columns(s.commits.by, series, 1)[0] ?? series.map(() => 0);
  const pct = percentages(week);
  return { total: sum(week), parts: series.map((x, i) => ({ series: x, value: week[i], pct: pct[i] })).filter((p) => p.value > 0) };
}

/** Whether a chart has nothing to draw. */
export function isEmpty(c: Pick<Chart, "values">): boolean {
  return c.values.every((row) => row.every((v) => v <= 0));
}

/** A stacked chart's scale: the tallest column's total (1 when there's nothing, so nothing divides by 0). */
export function stackMax(values: number[][]): number {
  return Math.max(0, ...values.map(sum)) || 1;
}

/** A line chart's scale: its highest point (1 when there's nothing). */
export function lineMax(values: number[][]): number {
  return Math.max(0, ...values.flat()) || 1;
}
