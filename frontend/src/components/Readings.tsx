import { useCallback, useEffect, useState } from "react";
import { api, type SystemReading, type Usage } from "../lib/api";
import { useServerEvents, type ServerEvent } from "../lib/events";
import { cx } from "../lib/format";
import type { Reading } from "../lib/readings";
import { usePoll } from "../hooks/usePoll";
import { HoverTip } from "./HoverTip";
import { Meter } from "./Meter";

/** Claude plan usage, as in Claude Code's /usage, polled every 2 minutes while live. */
export function useUsage(live: boolean): Usage | null {
  const [u, setU] = useState<Usage | null>(null);
  usePoll(live ? () => api.usage().then(setU).catch(() => {}) : null, 120_000);
  return u;
}

/** This Mac's CPU temperature and memory, read on (re)connect and kept current by `system` events. */
export function useSystem(live: boolean): SystemReading | null {
  const [r, setR] = useState<SystemReading | null>(null);
  useEffect(() => {
    if (live) api.system().then(setR).catch(() => {});
  }, [live]);
  useServerEvents(useCallback((e: ServerEvent) => e.type === "system" && setR(e.system), []));
  return r;
}

// Whole class names, so Tailwind finds them.
const fill = (r: Reading) => (r.tone === "bad" ? "bg-bad" : r.tone === "warn" ? "bg-warn" : "bg-accent");
const text = (r: Reading) => (r.tone === "bad" ? "text-bad" : r.tone === "warn" ? "text-warn" : "text-fg-2");
const stroke = (r: Reading) => (r.tone === "bad" ? "stroke-bad" : r.tone === "warn" ? "stroke-warn" : "stroke-accent");

/** A reading as a 14 px ring filled to its percent in its tone, with its tooltip: the status pill's session wherever
 *  the meters aren't. Hidden from screen readers: the pill's label says it. */
export function ReadingRing({ r, className }: { r: Reading & { pct: number }; className?: string }) {
  return (
    <span title={r.tip.join(". ")} aria-hidden="true" data-ring={r.tone ?? "normal"} className={cx("flex shrink-0", className)}>
      <svg viewBox="0 0 14 14" className="size-3.5 -rotate-90" aria-hidden="true">
        <circle cx="7" cy="7" r="5.5" fill="none" strokeWidth="2" className="stroke-ink-700" />
        <circle cx="7" cy="7" r="5.5" fill="none" strokeWidth="2" pathLength={100} strokeDasharray={`${Math.max(0, Math.min(100, r.pct))} 100`} className={stroke(r)} />
      </svg>
    </span>
  );
}

/** The readings as compact meters in the top bar, each with its tooltip. `bars` hides the bars where they don't fit
 *  (below 1440 px with the five tabs, below 1536 px beside a Simulator or Live view tab), leaving the values. */
export function BarReadings({ readings, className, bars }: { readings: Reading[]; className?: string; bars?: string }) {
  if (!readings.length) return null;
  return (
    <div className={cx("flex items-center gap-3.5 font-mono text-[11px] tabular-nums", className)} aria-label="Usage and this Mac" role="group">
      {readings.map((r) => (
        <HoverTip
          key={r.key}
          className="gap-1.5"
          tip={r.tip.map((line, i) => (
            <span key={i} className={i ? "text-fg-3" : "text-fg-2"}>{line}</span>
          ))}
        >
          <span className="text-fg-3">{r.label}</span>
          {r.pct != null && (
            <span className={cx("w-[34px]", bars)}>
              <Meter pct={r.pct} tone={fill(r)} />
            </span>
          )}
          <span className={text(r)}>{r.value}</span>
        </HoverTip>
      ))}
    </div>
  );
}

/** The readings as rows of the status menu: label, meter, value. */
export function ReadingRows({ readings, className }: { readings: Reading[]; className?: string }) {
  return readings.map((r) => (
    <div key={r.key} data-reading={r.key} title={r.tip.join("\n")} className={cx("grid grid-cols-[74px_1fr_auto] items-center gap-2.5 border-t border-line px-3 py-2 text-[12.5px]", className)}>
      <span className="text-fg-3">{r.label}</span>
      <span>{r.pct != null && <Meter pct={r.pct} tone={fill(r)} />}</span>
      <span className={cx("font-mono text-[11px] tabular-nums", text(r))}>{r.value}</span>
    </div>
  ));
}
