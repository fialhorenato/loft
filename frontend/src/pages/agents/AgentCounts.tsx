import { Link } from "react-router";
import { Waypoints } from "lucide-react";
import { cx } from "../../lib/format";
import { liveHref } from "../../lib/liveView";

/** "48 total · 6 working" and the Live view link, which opens on `team` (the open agent's): under the roster's title,
 *  and on a phone in a line under the chat header. The link drops under the counts when they don't fit side by side. */
export function AgentCounts({ total, working, team, phone = false }: { total: number; working: number; team?: string; phone?: boolean }) {
  return (
    <div className="flex flex-wrap items-center justify-between gap-x-2 gap-y-1.5">
      <span className="whitespace-nowrap font-mono text-[11px] text-fg-3">
        {total} total · <span className={working ? "text-accent" : ""}>{working} working</span>
      </span>
      <Link
        to={liveHref(team)}
        className={cx(
          "ml-auto inline-flex items-center gap-1.5 rounded-full border border-line-strong px-2.5 font-sans text-[11.5px] text-fg-2 transition-colors hover:bg-ink-800 hover:text-fg focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-accent",
          phone ? "hit-44 h-[26px]" : "h-[22px]",
        )}
      >
        <Waypoints className="size-3 text-accent" aria-hidden /> Live view
      </Link>
    </div>
  );
}
