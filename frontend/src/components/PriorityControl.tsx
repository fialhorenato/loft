import { useEffect, useId, useState } from "react";
import { cx } from "../lib/format";
import { errorText } from "../lib/useAction";
import { PRIORITIES, priorityChip, priorityChoice, priorityLabelLine, type Priority } from "../lib/priority";
import { ElasticPill } from "./ElasticPill";
import { ErrorLine } from "./Callout";

/** A ticket's or a spec's Priority row: a `segmented` High / Normal / Low that saves on click. The new value shows at once and
 *  its pill breathes until `save` answers; a failure puts the old one back and says why. On GitHub, the label it sets is named under it. */
export function PriorityControl({ value, github, save }: { value: Priority; github: boolean; save: (p: Priority) => Promise<unknown> }) {
  const [shown, setShown] = useState<Priority>(value);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const labelId = useId();
  // The issue changed (the save's own answer, another device, GitHub): show it.
  useEffect(() => setShown(value), [value]);

  const pick = async (p: Priority) => {
    if (pending || p === priorityChoice(shown)) return;
    const was = shown;
    setShown(p);
    setPending(true);
    setError(null);
    try {
      await save(p);
    } catch (e) {
      setShown(was);
      setError(`Couldn't save the priority: ${errorText(e).replace(/\.$/, "")}.`);
    } finally {
      setPending(false);
    }
  };

  return (
    <div className="space-y-1.5">
      <div className="flex flex-wrap items-center gap-x-4 gap-y-1.5">
        <span className="text-[13px] text-fg-2" id={labelId}>Priority</span>
        <div role="group" aria-labelledby={labelId} aria-busy={pending} className="relative inline-flex items-center rounded-full border border-line bg-ink-900 p-0.5">
          <ElasticPill className={cx("inset-y-0.5 bg-white/10", pending && "animate-breathe")} />
          {PRIORITIES.map(([p, text]) => (
            <button
              key={p}
              type="button"
              data-tab
              aria-pressed={p === priorityChoice(shown)}
              onClick={() => pick(p)}
              className={cx("relative rounded-full px-3 py-1 text-[13px] transition-colors", p === priorityChoice(shown) ? "text-fg" : "text-fg-3 hover:text-fg")}
            >
              {text}
            </button>
          ))}
        </div>
      </div>
      {github && <div className="font-mono text-[11px] text-fg-3">{priorityLabelLine(shown)}</div>}
      <ErrorLine error={error} />
    </div>
  );
}

/** The neutral chip a board card shows at the right of its title row: "↑ High" or "↓ Low", nothing for Normal. */
export function PriorityChip({ value }: { value: Priority | undefined }) {
  const c = priorityChip(value);
  return c && <span className={cx("chip shrink-0", c.className)} title="Priority">{c.text}</span>;
}
