/** The Home's Stats tab: calendar weeks (the server's local time, starting on Monday) and the "This week so far" KPIs. */

/** One number per week, oldest first (the last is this week so far), last week's up to the same moment as now, and
 *  the same split by project (commits, PRs, tickets) or by agent id (runs, cost). */
export type WeekSeries = { weeks: number[]; previous: number; by: Record<string, number[]> };

/** `GET /api/stats/weeks`. */
export type WeekStats = {
  now: string;
  /** Each week's Monday 00:00, oldest first: the last is this week. */
  weeks: string[];
  /** The same moment last week, up to which `previous` counts. */
  previous_until: string;
  commits: WeekSeries;
  prs_merged: WeekSeries;
  tickets_closed: WeekSeries;
  runs: WeekSeries;
  /** USD, the same API list-price equivalent as the agents summary. */
  cost_usd: WeekSeries;
  agents: { id: string; name: string | null }[];
  /** Commits per local day, oldest first (the last is today), by project. */
  daily: { days: string[]; by: Record<string, number[]> };
  /** The GitHub repos PRs and tickets are read from. */
  github_repos: number;
  /** "owner/repo: why" for each GitHub repo whose PRs or issues couldn't be read. */
  github_errors: string[];
};

/** PRs and tickets GitHub couldn't give: `missing` when no repo could be read, `partial` when some couldn't; `errors`
 *  says which and why. */
export type Gap = { kind: "missing" | "partial"; errors: string[] };

/** What GitHub left out of this week's PRs and tickets, if anything. */
export function githubGap(s: Pick<WeekStats, "github_repos" | "github_errors">): Gap | null {
  const errors = s.github_errors ?? [];
  if (errors.length === 0) return null;
  return { kind: errors.length >= (s.github_repos ?? 0) ? "missing" : "partial", errors };
}

/** The date and time written in the server's RFC 3339 string `iso` (its local time), as a Date to format in UTC: the
 *  labels then match the server's week whatever the browser's time zone. */
function serverClock(iso: string): Date {
  const m = iso.match(/^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2})/);
  return m ? new Date(Date.UTC(+m[1], +m[2] - 1, +m[3], +m[4], +m[5])) : new Date(NaN);
}

const UTC = { timeZone: "UTC" } as const;

/** "Mon Nov 30": the day this week started, the last of the server's week starts. */
export function weekStartLabel(starts: string[]): string {
  const start = starts[starts.length - 1];
  if (!start) return "";
  return serverClock(start).toLocaleDateString("en-US", { ...UTC, weekday: "short", month: "short", day: "numeric" }).replace(",", "");
}

/** "Thu 15:40": the moment last week is counted up to (the server's `previous_until`). */
export function comparedLabel(previousUntil: string): string {
  const d = serverClock(previousUntil);
  const day = d.toLocaleDateString("en-US", { ...UTC, weekday: "short" });
  const time = d.toLocaleTimeString("en-US", { ...UTC, hour: "2-digit", minute: "2-digit", hourCycle: "h23" });
  return `${day} ${time}`;
}

/** A sparkline point's tooltip: "this week so far" for the last week, else "week of Nov 23". */
export function weekTip(starts: string[], i: number): string {
  if (i === starts.length - 1) return "this week so far";
  return `week of ${serverClock(starts[i]).toLocaleDateString("en-US", { ...UTC, month: "short", day: "numeric" })}`;
}

/** An estimated cost: "$61", "$1,240", or cents under $10 ("$4.30"). */
export function fmtCost(usd: number): string {
  if (usd >= 10) return `$${Math.round(usd).toLocaleString("en-US")}`;
  return `$${usd.toFixed(2)}`;
}

/** A count with thousands separators: "1,204". */
export function fmtCount(n: number): string {
  return Math.round(n).toLocaleString("en-US");
}

export type Kpi = { key: string; label: string; value: number; previous: number; weeks: number[]; fmt: (n: number) => string; gap: Gap | null };

/** The five "This week so far" tiles, in order. */
export function weekKpis(s: WeekStats): Kpi[] {
  const tile = (key: string, label: string, series: WeekSeries, fmt = fmtCount, gap: Gap | null = null): Kpi => ({
    key,
    label,
    value: series.weeks[series.weeks.length - 1] ?? 0,
    previous: series.previous,
    weeks: series.weeks,
    fmt,
    gap,
  });
  const gap = githubGap(s);
  return [
    tile("commits", "Commits", s.commits),
    tile("prs", "PRs merged", s.prs_merged, fmtCount, gap),
    tile("tickets", "Tickets closed", s.tickets_closed, fmtCount, gap),
    tile("runs", "Agent runs", s.runs),
    tile("cost", "Estimated cost", s.cost_usd, fmtCost),
  ];
}

/** A sparkline's points in a `width` × `height` box, `pad` px from the top and bottom; a flat line sits at the bottom. */
export function sparkPoints(values: number[], width: number, height: number, pad = 3): [number, number][] {
  const max = Math.max(0, ...values);
  const step = values.length > 1 ? width / (values.length - 1) : 0;
  return values.map((v, i) => [i * step, height - pad - (max > 0 ? (v / max) * (height - 2 * pad) : 0)]);
}

/** The index of the point nearest to `x` on a sparkline of `count` points across `width`. */
export function sparkIndex(x: number, width: number, count: number): number {
  if (count <= 1 || width <= 0) return 0;
  return Math.max(0, Math.min(count - 1, Math.round((x / width) * (count - 1))));
}
