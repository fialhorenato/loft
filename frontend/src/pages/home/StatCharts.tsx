import { useMemo, useState } from "react";
import { cx } from "../../lib/format";
import { fmtCost, fmtCount, sparkIndex, type WeekStats } from "../../lib/weekStats";
import {
  agentSeries,
  agentWeeks,
  commitsPerWeek,
  isEmpty,
  lineMax,
  projectSeries,
  stackMax,
  teamShare,
  velocity,
  type AgentMode,
  type Chart,
  type Series,
  type VelocityMode,
} from "../../lib/statCharts";
import { useMorph } from "../../hooks/useMorph";
import { useWidth } from "../../hooks/useWidth";
import { Tip } from "../../components/Charts";
import { ElasticPill } from "../../components/ElasticPill";

/** Room under the plot for the x labels. */
const AXIS = 20;

/** The Stats tab's charts under the KPIs, all from the same week numbers: skeletons until they load. */
export function StatCharts({ data }: { data: WeekStats | null }) {
  if (!data) return <ChartSkeletons />;
  return <Loaded data={data} />;
}

function Loaded({ data }: { data: WeekStats }) {
  const projects = useMemo(() => projectSeries(data), [data]);
  const agents = useMemo(() => agentSeries(data), [data]);
  return (
    <>
      <TeamShare data={data} series={projects} />
      <div className="grid items-start gap-6 min-[1000px]:grid-cols-2">
        <CommitsPerWeek data={data} series={projects} />
        <Velocity data={data} series={projects} />
      </div>
      <RunsByAgent data={data} series={agents} />
    </>
  );
}

function ChartPanel({ title, sub, right, delay, children }: { title: string; sub?: string; right?: React.ReactNode; delay: number; children: React.ReactNode }) {
  return (
    <section aria-label={title} className="panel min-w-0 animate-rise px-5 py-[18px]" style={{ animationDelay: `${delay}ms` }}>
      <div className="flex min-h-7 flex-wrap items-center justify-between gap-x-3 gap-y-1">
        <h2 className="text-[16px] font-medium tracking-[-0.01em]">{title}</h2>
        {right}
      </div>
      {sub && <div className="mb-2.5 mt-0.5 font-mono text-[11px] text-fg-3">{sub}</div>}
      {children}
    </section>
  );
}

/** What the team worked on: one 100% bar of this week's commits by project, with a legend of percentages. */
function TeamShare({ data, series }: { data: WeekStats; series: Series[] }) {
  const share = useMemo(() => teamShare(data, series), [data, series]);
  const [hl, setHl] = useState<number | null>(null);
  const [hover, setHover] = useState<{ i: number; el: Element } | null>(null);
  const lit = hover?.i ?? hl;
  return (
    <ChartPanel
      title="What the team worked on"
      delay={70}
      right={share.total > 0 && <span className="font-mono text-[11px] text-fg-3">{fmtCount(share.total)} commit{share.total === 1 ? "" : "s"} this week</span>}
    >
      {share.parts.length === 0 ? (
        <p className="py-6 text-center text-[13.5px] text-fg-2">No commits this week.</p>
      ) : (
        <>
          <div
            className="open-left mt-3.5 flex h-3.5 gap-[2px]"
            role="img"
            aria-label={`This week's commits by project: ${share.parts.map((p) => `${p.series.label} ${p.pct}%`).join(", ")}`}
            onPointerLeave={() => setHover(null)}
          >
            {share.parts.map((p, i) => (
              <div
                key={p.series.key}
                className={cx("h-full min-w-[3px] rounded-[4px] transition-opacity duration-200", lit !== null && lit !== i && "opacity-40")}
                style={{ flexGrow: p.value, flexBasis: 0, background: p.series.color }}
                onPointerEnter={(e) => setHover({ i, el: e.currentTarget })}
              />
            ))}
          </div>
          {hover && share.parts[hover.i] && (
            <Tip anchor={hover.el}>
              <span className="text-fg">{share.parts[hover.i].series.label}</span>
              <span className="text-fg-3">
                {" "}· {fmtCount(share.parts[hover.i].value)} commit{share.parts[hover.i].value === 1 ? "" : "s"} · {share.parts[hover.i].pct}%
              </span>
            </Tip>
          )}
          <Legend series={share.parts.map((p) => p.series)} extra={share.parts.map((p) => `${p.pct}%`)} hl={lit} onHl={setHl} />
        </>
      )}
    </ChartPanel>
  );
}

function CommitsPerWeek({ data, series }: { data: WeekStats; series: Series[] }) {
  const chart = useMemo(() => commitsPerWeek(data, series), [data, series]);
  const [hl, setHl] = useState<number | null>(null);
  return (
    <ChartPanel title="Commits per week" sub="by project · 9 weeks" delay={140}>
      <StackedBars chart={chart} height={200} fmt={fmtCount} hl={hl} empty="No commits in the last 9 weeks." label="Commits per week by project" />
      {!isEmpty(chart) && <Legend series={chart.series} hl={hl} onHl={setHl} />}
    </ChartPanel>
  );
}

function Velocity({ data, series }: { data: WeekStats; series: Series[] }) {
  const [mode, setMode] = useState<VelocityMode>("days");
  const chart = useMemo(() => velocity(data, mode, series), [data, mode, series]);
  const [hl, setHl] = useState<number | null>(null);
  const days = mode === "days";
  return (
    <ChartPanel
      title="Velocity"
      sub={days ? "commits per day · last 7 days" : "commits per week · last 7 weeks"}
      delay={210}
      right={<Segmented label="Velocity by" value={mode} onChange={setMode} options={[["days", "Days"], ["weeks", "Weeks"]]} />}
    >
      <Lines chart={chart} height={200} hl={hl} empty={days ? "No commits in the last 7 days." : "No commits in the last 7 weeks."} label={days ? "Commits per day by project" : "Commits per week by project"} />
      {!isEmpty(chart) && <Legend series={chart.series} hl={hl} onHl={setHl} />}
    </ChartPanel>
  );
}

function RunsByAgent({ data, series }: { data: WeekStats; series: Series[] }) {
  const [mode, setMode] = useState<AgentMode>("runs");
  const chart = useMemo(() => agentWeeks(data, mode, series), [data, mode, series]);
  const [hl, setHl] = useState<number | null>(null);
  const runs = mode === "runs";
  return (
    <ChartPanel
      title="Runs and cost by agent"
      sub={runs ? "runs per week · 9 weeks" : "estimated cost per week · 9 weeks"}
      delay={280}
      right={<Segmented label="Show" value={mode} onChange={setMode} options={[["runs", "Runs"], ["cost", "Cost"]]} />}
    >
      <StackedBars
        chart={chart}
        height={220}
        fmt={runs ? fmtCount : fmtCost}
        hl={hl}
        empty={runs ? "No agent runs in the last 9 weeks." : "No agent cost in the last 9 weeks."}
        label={runs ? "Agent runs per week by agent" : "Estimated cost per week by agent"}
      />
      {!isEmpty(chart) && <Legend series={chart.series} hl={hl} onHl={setHl} />}
    </ChartPanel>
  );
}

/** The legend: hovering an entry highlights its series and dims the rest to about 40%. */
function Legend({ series, extra, hl, onHl }: { series: Series[]; extra?: string[]; hl: number | null; onHl: (i: number | null) => void }) {
  return (
    <ul className="mt-3 flex flex-wrap gap-x-3.5 gap-y-1 text-[12px]" onPointerLeave={() => onHl(null)}>
      {series.map((s, i) => (
        <li
          key={s.key}
          className={cx("inline-flex cursor-default items-center gap-1.5 py-0.5 text-fg-2 transition-opacity duration-200", hl !== null && hl !== i && "opacity-40")}
          onPointerEnter={() => onHl(i)}
        >
          <i aria-hidden className="size-2.5 rounded-[3px]" style={{ background: s.color }} />
          {s.label}
          {extra && <span className="font-mono text-[11px] text-fg-3">{extra[i]}</span>}
        </li>
      ))}
    </ul>
  );
}

/** A small `segmented` switch between views, with the elastic active pill. */
function Segmented<T extends string>({ label, value, onChange, options }: { label: string; value: T; onChange: (v: T) => void; options: [T, string][] }) {
  return (
    <div role="group" aria-label={label} className="relative inline-flex items-center rounded-full border border-line bg-ink-900 p-0.5">
      <ElasticPill className="inset-y-0.5 bg-white/10" />
      {options.map(([v, text]) => (
        <button
          key={v}
          type="button"
          data-tab
          aria-pressed={v === value}
          onClick={() => onChange(v)}
          className={cx("hit-44 rounded-full px-[11px] py-[3px] text-[12px] transition-colors", v === value ? "text-fg" : "text-fg-3 hover:text-fg")}
        >
          {text}
        </button>
      ))}
    </div>
  );
}

/** A chart's empty state: one centred line over the baseline. */
function Empty({ text }: { text: string }) {
  return <div className="flex h-[calc(100%-10px)] items-center justify-center border-b border-line-strong text-[13.5px] text-fg-2">{text}</div>;
}

/** A path for a bar with its top corners rounded by `r` and a square foot on the baseline. */
function topRounded(x: number, y: number, w: number, h: number, r: number): string {
  const rr = Math.max(0, Math.min(r, w / 2, h));
  return `M${x},${y + h}V${y + rr}Q${x},${y} ${x + rr},${y}H${x + w - rr}Q${x + w},${y} ${x + w},${y + rr}V${y + h}Z`;
}

/** The axis labels under a chart: on narrow charts every other one, keeping the last. */
function showLabel(i: number, n: number, width: number, narrow: number) {
  return width >= narrow || i % 2 === 0 || i === n - 1;
}

/** One row of a chart tooltip: the series' swatch and name, and its value. */
function TipRow({ s, value }: { s: Pick<Series, "color" | "label">; value: string }) {
  return (
    <div className="flex items-center justify-between gap-5">
      <span className="text-fg-2">
        <i aria-hidden className="mr-1.5 inline-block size-2 rounded-[2px]" style={{ background: s.color }} />
        {s.label}
      </span>
      <span className="text-fg tabular-nums">{value}</span>
    </div>
  );
}

/**
 * Stacked bars, one column per point, segments in series order from the baseline with 2px gaps and a rounded top. A
 * partial point (this week so far) is lighter. Bars grow from the baseline; new values morph. Hovering a column shows
 * each series' value and dims the other columns.
 */
function StackedBars({ chart, height, fmt, hl, empty, label }: { chart: Chart; height: number; fmt: (n: number) => string; hl: number | null; empty: string; label: string }) {
  const { ref, width } = useWidth<HTMLDivElement>();
  const values = useMorph(chart.values, chart.series.map((s) => s.key).join("\n"));
  const [col, setCol] = useState<number | null>(null);
  const [anchor, setAnchor] = useState<SVGRectElement | null>(null);
  if (isEmpty(chart)) return <div ref={ref} style={{ height }}><Empty text={empty} /></div>;
  const n = chart.points.length;
  const plot = height - AXIS;
  const max = stackMax(values) * 1.05;
  const gap = Math.max(6, width * 0.018);
  const bw = Math.max(1, (width - gap * (n - 1)) / n);
  const x = (i: number) => i * (bw + gap);
  const tops = values.map((row) => plot - (row.reduce((a, b) => a + b, 0) / max) * plot);
  return (
    <div ref={ref} className="relative" style={{ height }} onPointerLeave={() => setCol(null)}>
      {width > 0 && (
        <svg width={width} height={height} className="block overflow-visible" role="img" aria-label={`${label}: ${chart.points.map((p, i) => `${p.title} ${fmt(chart.values[i].reduce((a, b) => a + b, 0))}`).join(", ")}`}>
          {[0.5, 1].map((f) => (
            <line key={f} x1={0} x2={width} y1={plot - (f / 1.05) * plot} y2={plot - (f / 1.05) * plot} stroke="var(--color-line)" />
          ))}
          {values.map((row, i) => {
            let base = plot;
            const top = row.reduce((last, v, j) => (v > 0 ? j : last), -1);
            return (
              <g key={i} className="bar-grow" style={{ animationDelay: `${150 + i * 30}ms` }}>
                {row.map((v, j) => {
                  const h = (v / max) * plot;
                  const y = base - h;
                  base = y;
                  if (h <= 0) return null;
                  const dim = (col !== null && col !== i) || (hl !== null && hl !== j);
                  // A 2px gap of surface over every segment but the top one, which gets the rounded end.
                  return (
                    <path
                      key={chart.series[j].key}
                      d={j === top ? topRounded(x(i), y, bw, h, 4) : `M${x(i)},${y + Math.min(2, h / 2)}h${bw}v${Math.max(h - 2, h / 2)}h${-bw}Z`}
                      fill={chart.series[j].color}
                      opacity={(chart.points[i].partial ? 0.6 : 1) * (dim ? 0.4 : 1)}
                      className="transition-opacity duration-200"
                    />
                  );
                })}
              </g>
            );
          })}
          {chart.points.map((p, i) =>
            showLabel(i, n, width, 520) ? (
              <text key={i} x={x(i) + bw / 2} y={height - 4} textAnchor="middle" fontSize={10} className="fill-fg-3 font-mono">
                {p.label}
              </text>
            ) : null,
          )}
          {/* The column's hit area, wider than its bar; and, while it's hovered, the tooltip's anchor on top of it. */}
          {chart.points.map((_, i) => (
            <rect key={i} x={x(i) - gap / 2} y={0} width={bw + gap} height={plot} fill="transparent" onPointerEnter={() => setCol(i)} onPointerDown={() => setCol(i)} />
          ))}
          {col !== null && <rect ref={setAnchor} x={x(col)} y={tops[col]} width={bw} height={0} fill="none" pointerEvents="none" />}
        </svg>
      )}
      {col !== null && anchor && (
        <Tip anchor={anchor}>
          <div className="mb-1 text-fg">{chart.points[col].title}</div>
          {chart.series
            .map((s, j) => ({ s, v: chart.values[col][j] }))
            .reverse()
            .map(({ s, v }) => (
              <TipRow key={s.key} s={s} value={fmt(v)} />
            ))}
          {chart.series.length > 1 && (
            <div className="mt-1 flex justify-between gap-5 border-t border-line pt-1">
              <span className="text-fg-3">Total</span>
              <span className="text-fg tabular-nums">{fmt(chart.values[col].reduce((a, b) => a + b, 0))}</span>
            </div>
          )}
        </Tip>
      )}
    </div>
  );
}

/** One line per series, drawn left to right; new values morph. Hovering shows a crosshair, the points on it and a
 *  tooltip with each series' value. */
function Lines({ chart, height, hl, empty, label }: { chart: Chart; height: number; hl: number | null; empty: string; label: string }) {
  const { ref, width } = useWidth<HTMLDivElement>();
  const values = useMorph(chart.values, chart.series.map((s) => s.key).join("\n"));
  const [at, setAt] = useState<number | null>(null);
  const [anchor, setAnchor] = useState<SVGRectElement | null>(null);
  if (isEmpty(chart)) return <div ref={ref} style={{ height }}><Empty text={empty} /></div>;
  const n = chart.points.length;
  const pad = 8;
  const plot = height - AXIS;
  const max = lineMax(values) * 1.1;
  const X = (i: number) => pad + (n > 1 ? (i * (width - 2 * pad)) / (n - 1) : 0);
  const Y = (v: number) => pad + (plot - pad) * (1 - v / max);
  const move = (e: React.PointerEvent) => {
    const r = e.currentTarget.getBoundingClientRect();
    setAt(sparkIndex(e.clientX - r.left - pad, r.width - 2 * pad, n));
  };
  const highest = at === null ? 0 : Math.min(...values[at].map(Y));
  return (
    <div ref={ref} className="relative" style={{ height }}>
      {width > 0 && (
        <svg
          width={width}
          height={height}
          className="block cursor-crosshair touch-none overflow-visible"
          role="img"
          aria-label={`${label}: ${chart.series.map((s, j) => `${s.label} ${chart.values.map((row) => row[j]).join(", ")}`).join("; ")}`}
          onPointerMove={move}
          onPointerDown={move}
          onPointerLeave={() => setAt(null)}
        >
          {[0, 0.5, 1].map((f) => (
            <line key={f} x1={pad} x2={width - pad} y1={pad + (plot - pad) * f} y2={pad + (plot - pad) * f} stroke="var(--color-line)" />
          ))}
          {at !== null && <line x1={X(at)} x2={X(at)} y1={pad} y2={plot} stroke="var(--color-line-strong)" />}
          {chart.series.map((s, j) => (
            <path
              key={s.key}
              d={`M${values.map((row, i) => `${X(i)},${Y(row[j])}`).join("L")}`}
              pathLength={1}
              className="spark-draw transition-opacity duration-200"
              style={{ animationDelay: `${150 + j * 60}ms` }}
              opacity={hl !== null && hl !== j ? 0.4 : 1}
              fill="none"
              stroke={s.color}
              strokeWidth={2}
              strokeLinejoin="round"
              strokeLinecap="round"
            />
          ))}
          {at !== null &&
            chart.series.map((s, j) => <circle key={s.key} cx={X(at)} cy={Y(values[at][j])} r={4} fill={s.color} stroke="var(--color-ink-850)" strokeWidth={2} />)}
          {chart.points.map((p, i) =>
            showLabel(i, n, width, 480) ? (
              <text key={i} x={X(i)} y={height - 4} textAnchor={i === 0 ? "start" : i === n - 1 ? "end" : "middle"} fontSize={10} className="fill-fg-3 font-mono">
                {p.label}
              </text>
            ) : null,
          )}
          {at !== null && <rect ref={setAnchor} x={X(at)} y={highest - 4} width={0} height={0} fill="none" pointerEvents="none" />}
        </svg>
      )}
      {at !== null && anchor && (
        <Tip anchor={anchor}>
          <div className="mb-1 text-fg">{chart.points[at].title}</div>
          {chart.series.map((s, j) => (
            <TipRow key={s.key} s={s} value={fmtCount(chart.values[at][j])} />
          ))}
        </Tip>
      )}
    </div>
  );
}

/** Loading: `skeleton` blocks shaped like the four charts. */
function ChartSkeletons() {
  const block = (title: string, height: number, delay: number) => (
    <div className="panel px-5 py-[18px]" aria-busy="true" aria-label={`Loading ${title}`} style={{ animationDelay: `${delay}ms` }}>
      <div className="text-[16px] font-medium tracking-[-0.01em] text-fg-3">{title}</div>
      <div className="skeleton mt-3.5 rounded-lg" style={{ height }} />
    </div>
  );
  return (
    <>
      {block("What the team worked on", 40, 70)}
      <div className="grid gap-6 min-[1000px]:grid-cols-2">
        {block("Commits per week", 220, 140)}
        {block("Velocity", 220, 210)}
      </div>
      {block("Runs and cost by agent", 240, 280)}
    </>
  );
}
