import { useId, useState } from "react";
import { ChevronDown, TriangleAlert } from "lucide-react";
import type { WorkflowCheck } from "../lib/api";
import { codeParts } from "../lib/deliveryState";
import { cx } from "../lib/format";
import { Callout } from "./Callout";

/** Text with `code` spans, as the server words a warning. */
function Ticks({ text }: { text: string }) {
  return <>{text.split("`").map((part, i) => (i % 2 ? <code key={i} className="font-mono text-[11.5px] text-fg">{part}</code> : part))}</>;
}

/** The workflow check of a private repo, on the end-of-planning card: what its workflows spend on the draft spec PR
 *  for nothing, and the Actions minutes each ticket will spend. A warning only: it blocks nothing. */
export function WorkflowWarnings({ check, className }: { check: WorkflowCheck; className?: string }) {
  return (
    <Callout tone="warn" icon={<TriangleAlert />} className={className}>
      <div data-workflow-warnings>
        <div className="text-fg">Its workflows spend more Actions minutes than they need to on this private repo.</div>
        <ul className="mt-1 list-disc space-y-1 pl-4">
          {check.warnings.map((w) => (
            <li key={`${w.workflow}:${w.kind}`}>
              <Ticks text={w.text} />
            </li>
          ))}
        </ul>
        <div className="mt-1.5 text-fg-3">{check.text} Loft changes no workflow, and the Delivery runs either way.</div>
      </div>
    </Callout>
  );
}

/** A "More" or "Details" link that opens what it controls. */
export function Disclosure({ open, onToggle, controls, children }: { open: boolean; onToggle: () => void; controls: string; children: string }) {
  return (
    <button type="button" aria-expanded={open} aria-controls={controls} onClick={onToggle} className="inline-flex items-center gap-0.5 text-[12.5px] text-fg-3 underline decoration-line-strong underline-offset-[3px] hover:text-fg">
      {children}
      <ChevronDown className={cx("size-3 shrink-0", open && "rotate-180")} />
    </button>
  );
}

/** The same check on the Delivery card: one line at the bottom, with each workflow's finding behind Details. A fix
 *  that is YAML is a code block that scrolls sideways instead of wrapping. */
export function WorkflowLine({ check }: { check: WorkflowCheck }) {
  const [open, setOpen] = useState(false);
  const id = useId();
  return (
    <div className="grid gap-2 border-t border-line pt-2.5" data-workflow-warnings>
      <div className="flex items-center gap-2 text-[12.5px] text-fg-2">
        <TriangleAlert className="size-3.5 shrink-0 text-warn" />
        <span className="min-w-0 flex-1">Workflows use extra Actions minutes.</span>
        <Disclosure open={open} onToggle={() => setOpen(!open)} controls={id}>Details</Disclosure>
      </div>
      <div id={id} hidden={!open} className="grid gap-2.5 text-[12.5px] text-fg-2 @min-[440px]:pl-[22px]">
        {check.warnings.map((w) => (
          <div key={`${w.workflow}:${w.kind}`} className="min-w-0">
            <div className="font-mono text-[11.5px] text-fg-3">{w.workflow}</div>
            <div>
              {codeParts(w.text).map((p, i) =>
                p.kind === "block" ? (
                  <pre key={i} tabIndex={0} role="region" aria-label="Workflow fix" className="mt-1 overflow-x-auto rounded-lg border border-line bg-[#050606] px-2.5 py-2 font-mono text-[11.5px] leading-relaxed whitespace-pre text-fg">{p.text}</pre>
                ) : p.kind === "code" ? (
                  <code key={i} className="rounded-[5px] bg-ink-800 px-1 py-px font-mono text-[11.5px] whitespace-nowrap text-fg">{p.text}</code>
                ) : (
                  p.text
                ),
              )}
            </div>
          </div>
        ))}
        <p className="text-fg-3">{check.text} Loft changes no workflow; the Delivery runs either way.</p>
      </div>
    </div>
  );
}
