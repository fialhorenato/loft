import { useNow } from "../lib/useNow";
import { fmtDuration } from "../lib/time";
import { fmtDone, runElapsed } from "../lib/runTimer";
import { cx } from "../lib/format";

/** Time since `startedAt` (the agent's `last_run_at`), ticking every second. Only this span re-renders. */
export function RunTimer({ startedAt, className }: { startedAt: string | null | undefined; className?: string }) {
  const now = useNow(1000);
  return <span className={cx("tabular-nums", className)}>{fmtDuration(runElapsed(startedAt, now))}</span>;
}

/**
 * The chat's run line: `✻ 2m 23s · Reading CI logs` while running, `✻ Done in 2m 23s · Thu 16:23` after. Its one live
 * region holds only the text, so a screen reader announces what changes, never the ticking timer (hidden from it).
 */
export function RunIndicator(
  props: { running: true; startedAt: string | null | undefined; status?: string; wrap?: boolean } | { running: false; durationMs: number; endedAt: string },
) {
  // `wrap`: a long status goes on to a second line, the star and the clock staying on the first.
  const wrap = props.running && props.wrap;
  return (
    <div className={cx("flex min-w-0 gap-2 py-2 pl-1 font-mono text-[12px] text-fg-2", wrap ? "items-start" : "items-center")}>
      <span className={cx("inline-block shrink-0 text-[15px] leading-none text-accent", props.running && "motion-safe:animate-star")} aria-hidden="true">✻</span>
      {props.running ? (
        <span className={wrap ? "min-w-0 [overflow-wrap:anywhere]" : "truncate"}>
          <span aria-hidden="true">
            <RunTimer startedAt={props.startedAt} />
            {props.status && " · "}
          </span>
          <span role="status">{props.status}</span>
        </span>
      ) : (
        <span className="truncate text-fg-3" role="status">{fmtDone(props.durationMs, props.endedAt)}</span>
      )}
    </div>
  );
}
