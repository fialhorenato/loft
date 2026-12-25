import { useState } from "react";
import { api } from "../lib/api";
import { cx } from "../lib/format";
import { useAction } from "../lib/useAction";
import { runningSteps, stepName, type FlowProposal, type FlowStep } from "../lib/loftflow";
import type { NeedsYouItem } from "../lib/needsYou";
import { ErrorLine } from "./Callout";
import { RoleChip } from "./LoftFlowCard";
import { NeedsYouHead, UrgencyDot } from "./NeedsYouHead";
import { toast } from "./FloatingBar";

/** How long a resolved item takes to slide out and collapse (`.row-out`). */
const OUT_MS = 320;
const DONE = { approve: "LoftFlow updated", reject: "Proposal rejected" };
type Decision = keyof typeof DONE;

/** A Lead's proposed LoftFlow in Needs you: the head every item has, its reason, the flow Now and the Proposed one side
 *  by side (stacked on a phone), and Approve or Reject. Approving applies it; nothing changes before. */
export function LoftFlowProposal({ item, fresh = true, onDone }: { item: NeedsYouItem; fresh?: boolean; onDone: () => void }) {
  const p = item.loftflow!;
  const act = useAction();
  const [doing, setDoing] = useState<string | null>(null);
  const [leaving, setLeaving] = useState(false);
  // Decided here, from the proposal's id: the item itself only links to this card, so no client can approve a flow
  // it doesn't draw.
  const send = (d: Decision) => {
    setDoing(d);
    act.run(async () => {
      await api.decideLoftflow(p.id, d);
      toast(DONE[d]);
      setLeaving(true);
      setTimeout(onDone, OUT_MS);
    });
  };
  const button = (d: Decision, label: string, primary: boolean) => (
    <button
      type="button"
      className={cx(primary ? "btn-primary" : "btn", act.busy && doing === d && "animate-breathe disabled:opacity-100")}
      disabled={act.busy || leaving}
      aria-busy={act.busy && doing === d}
      onClick={() => send(d)}
    >
      {label}
    </button>
  );
  return (
    <li className={cx("grid grid-rows-[1fr]", leaving && "row-out")} data-needs-you="loftflow">
      <div className="min-h-0 overflow-hidden">
        <div className="panel flex gap-3 p-4">
          <UrgencyDot item={item} />
          <div className="min-w-0 flex-1 space-y-4">
            <NeedsYouHead item={item} fresh={fresh} />
            <blockquote className="border-l-2 border-line-strong pl-3 text-[13.5px] text-fg-2 [overflow-wrap:anywhere]">{item.text || item.reason}</blockquote>
            {p.stale && (
              <p className="text-[13px] text-warn" data-loftflow-stale>
                You changed the LoftFlow after the Lead proposed this. Approving replaces your change with the Proposed flow.
              </p>
            )}
            <div className="grid gap-4 sm:grid-cols-2">
              <Column title="Now" steps={p.now.steps} roles={p.roles} />
              <Column title="Proposed" steps={p.proposed.steps} roles={p.roles} />
            </div>
            <div className="flex flex-wrap items-center gap-2">
              {button("approve", "Approve", true)}
              {button("reject", "Reject", false)}
            </div>
            <ErrorLine error={act.error} />
          </div>
        </div>
      </div>
    </li>
  );
}

/** One flow, read-only: each running step's number, name and role chips, drawn like the editor's but with nothing to
 *  edit. */
function Column({ title, steps, roles }: { title: string; steps: FlowStep[]; roles: FlowProposal["roles"] }) {
  const role = (r: string) => roles.find((x) => x.role === r) ?? { role: r, label: r, agent: null };
  return (
    <section className="min-w-0 space-y-2" aria-label={title}>
      <div className="eyebrow">{title}</div>
      <ol className="divide-y divide-line rounded-xl border border-line">
        {runningSteps(steps).map((s, i) => (
          <li key={i} className="flex items-center gap-2 px-3 py-2.5 sm:gap-3 sm:px-4">
            <span className="w-4 shrink-0 font-mono text-[12px] text-fg-3">{i + 1}</span>
            <span className="w-[5.5rem] shrink-0 text-[13.5px] text-fg sm:w-24">{stepName(s)}</span>
            <span className="flex min-w-0 flex-wrap gap-1.5">
              {s.roles.map((r) => (
                <RoleChip key={r.role} role={role(r.role)} label={r.label} />
              ))}
            </span>
          </li>
        ))}
      </ol>
    </section>
  );
}
