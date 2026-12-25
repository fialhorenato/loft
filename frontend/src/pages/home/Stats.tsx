import { useCallback, useEffect, useState } from "react";
import { api } from "../../lib/api";
import { cx } from "../../lib/format";
import { loadError } from "../../lib/forYou";
import { comparedLabel, sparkIndex, sparkPoints, weekKpis, weekStartLabel, weekTip, type Kpi, type WeekStats } from "../../lib/weekStats";
import { useCountUp } from "../../hooks/useCountUp";
import { useWidth } from "../../hooks/useWidth";
import { Tip } from "../../components/Charts";
import { StatCharts } from "./StatCharts";

const SPARK_H = 34;

/** The Home's Stats tab (`/stats`): this calendar week so far against last week up to the same moment, then the charts.
 *  When the numbers can't load, the KPIs' error stands for the whole tab. */
export function Stats() {
  const [data, setData] = useState<WeekStats | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const load = useCallback(() => {
    setErr(null);
    api
      .weekStats()
      .then(setData)
      .catch((e) => setErr(loadError(e)));
  }, []);
  useEffect(load, [load]);
  return (
    <div className="space-y-6">
      <WeekKpis data={data} err={err} onRetry={load} />
      {!(err && !data) && <StatCharts data={data} />}
    </div>
  );
}

/** "This week so far": five `stat-tile`s in one frame, each with last week's value up to now and a 12-week sparkline. */
function WeekKpis({ data, err, onRetry }: { data: WeekStats | null; err: string | null; onRetry: () => void }) {
  const kpis = data ? weekKpis(data) : null;
  return (
    <section aria-label="This week so far" className="animate-rise">
      <div className="mb-2.5 flex flex-wrap items-baseline justify-between gap-x-4 gap-y-1">
        <h2 className="eyebrow">This week so far{data && ` · ${weekStartLabel(data.weeks)} – now`}</h2>
        {data && <div className="font-mono text-[11px] text-fg-3">compared with last week up to {comparedLabel(data.previous_until)}</div>}
      </div>
      {err && !data ? (
        <div className="panel flex flex-wrap items-center gap-3 px-5 py-5">
          <p className="min-w-0 flex-1 text-[13px] text-bad">Couldn't load this week's numbers: {err}</p>
          <button type="button" className="btn" onClick={onRetry}>Try again</button>
        </div>
      ) : (
        <div
          className="grid grid-cols-2 gap-px overflow-hidden rounded-2xl border border-line bg-line min-[1000px]:grid-cols-5"
          aria-busy={kpis ? undefined : "true"}
          aria-label={kpis ? undefined : "Loading this week's numbers"}
        >
          {kpis
            ? kpis.map((k, i) => <KpiTile key={k.key} kpi={k} index={i} starts={data!.weeks} last={i === kpis.length - 1} />)
            : [0, 1, 2, 3, 4].map((i) => <TileSkeleton key={i} last={i === 4} />)}
        </div>
      )}
    </section>
  );
}

/** Under 1000px the tiles sit two by two: the fifth takes the whole row. */
const LAST = "max-[999.98px]:col-span-2";

function KpiTile({ kpi, index, starts, last }: { kpi: Kpi; index: number; starts: string[]; last: boolean }) {
  const missing = kpi.gap?.kind === "missing";
  const shown = useCountUp(missing ? null : kpi.value, kpi.key !== "cost");
  const why = kpi.gap?.errors.join("\n");
  return (
    <div className={cx("min-w-0 bg-ink-850 px-5 py-4", last && LAST)}>
      <div className="eyebrow">{kpi.label}</div>
      {missing ? (
        <>
          <div className="mt-2 font-serif text-[40px] leading-none text-fg-3 max-[600px]:text-[32px]" aria-label="Not known">—</div>
          <div className="mt-1.5 font-mono text-[11px] text-warn/85">Couldn't read GitHub</div>
          {/* Where the sparkline goes: why, in two lines at most. */}
          <p className="mt-2.5 line-clamp-2 break-words font-mono text-[11px] leading-[17px] text-fg-3" style={{ height: SPARK_H }} title={why}>
            {kpi.gap!.errors[0]}
          </p>
        </>
      ) : (
        <>
          <div className="mt-2 font-serif text-[40px] leading-none tabular-nums max-[600px]:text-[32px]">{kpi.fmt(shown ?? 0)}</div>
          <div className="mt-1.5 font-mono text-[11px] text-fg-3">
            {kpi.fmt(kpi.previous)} last week
            {kpi.gap && (
              <span className="text-warn/85" title={why}>
                {" "}· incomplete<span className="sr-only">: {why}</span>
              </span>
            )}
          </div>
          <Sparkline values={kpi.weeks} starts={starts} fmt={kpi.fmt} delay={200 + index * 70} label={kpi.label} />
        </>
      )}
    </div>
  );
}

function TileSkeleton({ last }: { last: boolean }) {
  return (
    <div className={cx("bg-ink-850 px-5 py-4", last && LAST)}>
      <div className="skeleton h-3 w-20 rounded-lg" />
      <div className="skeleton mt-2 h-10 w-16 rounded-lg" />
      <div className="skeleton mt-1.5 h-3 w-24 rounded-lg" />
      <div className="skeleton mt-2.5 rounded-lg" style={{ height: SPARK_H }} />
    </div>
  );
}

/** 12 weeks in `{colors.seq-3}`, drawn left to right, this week's dot in the accent; hovering shows a week's value. */
function Sparkline({ values, starts, fmt, delay, label }: { values: number[]; starts: string[]; fmt: (n: number) => string; delay: number; label: string }) {
  const { ref: box, width } = useWidth<HTMLDivElement>();
  const [hover, setHover] = useState<number | null>(null);
  const [marker, setMarker] = useState<SVGCircleElement | null>(null);
  // 3px in from each side, so the end dots aren't cut.
  const pts = sparkPoints(values, Math.max(0, width - 6), SPARK_H).map(([x, y]) => [x + 3, y] as const);
  const end = pts[pts.length - 1];
  const move = (e: React.PointerEvent) => {
    const r = e.currentTarget.getBoundingClientRect();
    setHover(sparkIndex(e.clientX - r.left - 3, r.width - 6, values.length));
  };
  return (
    <div ref={box} className="mt-2.5" style={{ height: SPARK_H }}>
      {width > 0 && (
        <svg
          width={width}
          height={SPARK_H}
          className="block cursor-crosshair touch-none overflow-visible"
          role="img"
          aria-label={`${label}, last ${values.length} weeks: ${values.map(fmt).join(", ")}`}
          onPointerMove={move}
          onPointerDown={move}
          onPointerLeave={() => setHover(null)}
        >
          <path
            d={`M${pts.map(([x, y]) => `${x},${y}`).join("L")}`}
            pathLength={1}
            className="spark-draw"
            style={{ animationDelay: `${delay}ms` }}
            fill="none"
            stroke="var(--color-seq-3)"
            strokeWidth={1.5}
            strokeLinejoin="round"
            strokeLinecap="round"
          />
          {end && <circle cx={end[0]} cy={end[1]} r={3} fill="var(--color-accent)" className="pop-in [transform-box:fill-box] [transform-origin:center]" style={{ animationDelay: `${delay + 600}ms` }} />}
          {hover !== null && pts[hover] && <circle ref={setMarker} cx={pts[hover][0]} cy={pts[hover][1]} r={3} fill="var(--color-fg)" />}
        </svg>
      )}
      {hover !== null && marker && (
        <Tip anchor={marker}>
          <span className="text-fg">{fmt(values[hover])}</span>
          <span className="text-fg-3"> · {weekTip(starts, hover)}</span>
        </Tip>
      )}
    </div>
  );
}
