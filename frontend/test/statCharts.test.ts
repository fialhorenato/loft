// The Stats tab's charts (#598): the series, their colours and the numbers each chart draws.
import { test } from "node:test";
import assert from "node:assert/strict";
import { morphAt } from "../src/hooks/useMorph.ts";
import {
  agentSeries,
  agentWeeks,
  CHART_COLORS,
  commitsPerWeek,
  dayPoints,
  isEmpty,
  OTHER_COLOR,
  percentages,
  projectSeries,
  rankSeries,
  teamShare,
  velocity,
  weekPoints,
} from "../src/lib/statCharts.ts";
import type { WeekStats } from "../src/lib/weekStats.ts";

/** 12 Mondays, oldest first, ending with the week of Nov 30 2026, as a server at +09:00 writes them: the labels keep
 *  its days whatever the browser's time zone. */
const starts = Array.from({ length: 12 }, (_, i) => `${new Date(Date.UTC(2026, 8, 14 + i * 7)).toISOString().slice(0, 10)}T00:00:00+09:00`);
/** 14 days ending Thursday Dec 3 2026. */
const days = Array.from({ length: 14 }, (_, i) => {
  const d = new Date(2026, 10, 20 + i);
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
});
const flat = (v: number) => Array(12).fill(v);
const series = (by: Record<string, number[]>) => ({ weeks: flat(0), previous: 0, by });

function stats(over: Partial<WeekStats> = {}): WeekStats {
  return {
    now: new Date(2026, 11, 3, 15, 40).toISOString(),
    weeks: starts,
    previous_until: "",
    commits: series({}),
    prs_merged: series({}),
    tickets_closed: series({}),
    runs: series({}),
    cost_usd: series({}),
    agents: [],
    daily: { days, by: {} },
    github_repos: 0,
    github_errors: [],
    ...over,
  };
}

test("series: up to five by total in the window, the rest fold into Other", () => {
  const by = { a: flat(1), b: flat(5), c: flat(3), d: flat(2), e: flat(4), f: flat(1), g: flat(0) };
  const s = rankSeries([by], 9);
  assert.deepEqual(s.map((x) => x.label), ["b", "e", "c", "d", "a", "Other"], "ties sort by name; nothing in the window, no series");
  assert.deepEqual(s.map((x) => x.color), [...CHART_COLORS, OTHER_COLOR]);
  assert.deepEqual(s[5].keys, ["f"]);
});

test("series rank by the shown weeks only: older commits don't take a colour", () => {
  const old = [50, 50, 50, 0, 0, 0, 0, 0, 0, 0, 0, 0];
  const s = rankSeries([{ old, recent: flat(1) }], 9);
  assert.deepEqual(s.map((x) => x.key), ["recent"]);
});

test("agents rank by runs, then by cost, and show their names", () => {
  const s = agentSeries(
    stats({
      agents: [{ id: "a1", name: "Dev" }, { id: "a2", name: "Lead" }, { id: "a3", name: null }],
      runs: series({ a1: flat(2), a2: flat(2) }),
      cost_usd: series({ a1: flat(1), a2: flat(3), a3: flat(0.5) }),
    }),
  );
  assert.deepEqual(s.map((x) => x.label), ["Lead", "Dev", "a3"], "an agent with cost and no runs still shows; no name falls back to its id");
});

test("an entity keeps its colour across the project charts", () => {
  const s = stats({
    commits: series({ loft: flat(10), harbor: flat(4), pine: [...flat(1).slice(1), 0] }),
    daily: { days, by: { harbor: Array(14).fill(1), loft: Array(14).fill(2) } },
  });
  const colour = (key: string) => projectSeries(s).find((x) => x.key === key)!.color;
  const share = teamShare(s);
  assert.equal(share.parts.find((p) => p.series.key === "harbor")!.series.color, colour("harbor"));
  assert.equal(velocity(s, "days").series.find((x) => x.key === "harbor")!.color, colour("harbor"));
  assert.equal(commitsPerWeek(s).series.find((x) => x.key === "loft")!.color, CHART_COLORS[0]);
  assert.ok(!share.parts.some((p) => p.series.key === "pine"), "no commits this week, no slice");
});

test("percentages are whole and add up to 100", () => {
  assert.deepEqual(percentages([1, 1, 1]), [34, 33, 33]);
  assert.deepEqual(percentages([49, 31, 20, 15, 8, 5]), [38, 24, 16, 12, 6, 4]);
  assert.deepEqual(percentages([0, 0]), [0, 0]);
});

test("what the team worked on: this week's commits by project, Other included", () => {
  const by: Record<string, number[]> = {};
  ["a", "b", "c", "d", "e", "f", "g"].forEach((k, i) => (by[k] = [...flat(0).slice(1), 7 - i]));
  const share = teamShare(stats({ commits: series(by) }));
  assert.equal(share.total, 28);
  assert.deepEqual(share.parts.map((p) => [p.series.label, p.value, p.pct]), [["a", 7, 25], ["b", 6, 21], ["c", 5, 18], ["d", 4, 14], ["e", 3, 11], ["Other", 3, 11]]);
});

test("commits per week: 9 weeks stacked by project, this week marked so far", () => {
  const loft = Array.from({ length: 12 }, (_, i) => i);
  const c = commitsPerWeek(stats({ commits: series({ loft, harbor: flat(2) }) }));
  assert.equal(c.points.length, 9);
  assert.deepEqual(c.values[0], [3, 2], "the oldest shown week is the 4th of 12");
  assert.deepEqual(c.values[8], [11, 2]);
  assert.deepEqual(c.points[0], { label: "Oct 5", title: "Week of Oct 5", partial: false });
  assert.deepEqual(c.points[8], { label: "so far", title: "This week so far", partial: true });
  assert.ok(c.points.slice(0, 8).every((p) => !p.partial));
});

test("velocity: the last 7 days or the last 7 weeks, one line per project without Other", () => {
  const by: Record<string, number[]> = {};
  ["a", "b", "c", "d", "e", "f"].forEach((k, i) => (by[k] = flat(6 - i)));
  const dailyA = Array.from({ length: 14 }, (_, i) => i);
  const s = stats({ commits: series(by), daily: { days, by: { a: dailyA } } });
  const d = velocity(s, "days");
  assert.equal(d.series.length, 5);
  assert.ok(!d.series.some((x) => x.color === OTHER_COLOR));
  assert.deepEqual(d.values.map((r) => r[0]), [7, 8, 9, 10, 11, 12, 13]);
  assert.deepEqual(d.points.map((p) => p.label), ["Fri", "Sat", "Sun", "Mon", "Tue", "Wed", "Thu"]);
  assert.equal(d.points[6].title, "Today, Dec 3");
  assert.equal(d.points[0].title, "Fri, Nov 27");
  const w = velocity(s, "weeks");
  assert.equal(w.points.length, 7);
  assert.equal(w.points[6].label, "so far");
  assert.deepEqual(w.values[0], [6, 5, 4, 3, 2]);
});

test("runs and cost by agent: each agent per week, in the same order for both", () => {
  const s = stats({
    agents: [{ id: "x", name: "Dev" }, { id: "y", name: "QA" }],
    runs: series({ x: flat(3), y: flat(1) }),
    cost_usd: series({ x: flat(0.5), y: flat(2.25) }),
  });
  const runs = agentWeeks(s, "runs");
  const cost = agentWeeks(s, "cost");
  assert.deepEqual(runs.series.map((x) => x.label), ["Dev", "QA"]);
  assert.deepEqual(cost.series, runs.series);
  assert.equal(runs.values.length, 9);
  assert.deepEqual(runs.values[8], [3, 1]);
  assert.deepEqual(cost.values[8], [0.5, 2.25]);
});

test("empty charts", () => {
  const s = stats({ commits: series({ old: [5, ...flat(0).slice(1)] }) });
  assert.ok(isEmpty(commitsPerWeek(s)), "commits before the 9 weeks don't count");
  assert.ok(isEmpty(velocity(s, "days")));
  assert.ok(isEmpty(agentWeeks(s, "runs")));
  assert.deepEqual(teamShare(s), { total: 0, parts: [] });
  assert.ok(!isEmpty({ values: [[0, 1]] }));
});

test("points: fewer weeks or days than asked for", () => {
  assert.equal(weekPoints(starts.slice(-3), 9).length, 3);
  assert.equal(dayPoints(days.slice(-2), 7).length, 2);
});

test("a morph eases from the old values to the new and lands on them", () => {
  const from = [[0, 10]];
  const to = [[10, 0]];
  assert.deepEqual(morphAt(from, to, 0), from);
  const mid = morphAt(from, to, 0.5)[0];
  assert.ok(mid[0] > 5 && mid[1] < 5, "ease-out: past halfway at half the time");
  assert.equal(morphAt(from, to, 1), to);
  assert.deepEqual(morphAt([], [[4]], 0), [[0]], "new points start at 0");
});
