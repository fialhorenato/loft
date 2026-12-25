import { cx } from "../lib/format";
import { relTime } from "../lib/time";
import { kindTag, shortTitle, urgencyOf, type NeedsYouItem } from "../lib/needsYou";

const TONE = { bad: "bg-bad", warn: "bg-warn", accent: "bg-accent", muted: "bg-fg-3/40" } as const;
const TAG = { bad: "border-bad/40 text-bad", warn: "border-warn/40 text-warn", info: "border-info/40 text-info", good: "border-good/40 text-good" } as const;

/** A Needs you item's urgency dot, in the column left of its text. */
export function UrgencyDot({ item }: { item: NeedsYouItem }) {
  const urgency = urgencyOf(item.urgency);
  return <span className={cx("mt-1.5 size-2 shrink-0 rounded-full", TONE[urgency.tone])} title={urgency.label} />;
}

/** A Needs you item's head, the same for every kind: its kind tag, title, New when not seen before this visit, and
 *  "agent · project · 1h ago". */
export function NeedsYouHead({ item, fresh }: { item: NeedsYouItem; fresh: boolean }) {
  const tag = kindTag(item.type);
  const title = shortTitle(item.title, item.project);
  return (
    <div className="flex flex-wrap items-baseline gap-x-2 gap-y-0.5">
      <span className={cx("chip self-center !text-[10px] uppercase tracking-wide", TAG[tag.tone])}>{tag.label}</span>
      <h2 title={title.full} className={cx("min-w-0 text-[14px] [overflow-wrap:anywhere]", fresh ? "font-medium" : "font-normal text-fg-2")}>{title.text}</h2>
      {fresh && <span className="self-center rounded-full bg-accent/15 px-1.5 py-px font-mono text-[10px] font-medium uppercase tracking-wide text-accent">New</span>}
      <span className="font-mono text-[11px] text-fg-3">
        {[item.agent?.name, title.project].filter(Boolean).join(" · ")}
        {(item.agent?.name || title.project) && " · "}
        <span className="whitespace-nowrap">{relTime(item.created_at)}</span>
      </span>
    </div>
  );
}
