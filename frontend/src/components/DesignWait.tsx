import { useState } from "react";
import { Link } from "react-router";
import { Palette } from "lucide-react";
import { cx } from "../lib/format";
import { api, type DesignWait as Wait } from "../lib/api";
import { useAction } from "../lib/useAction";
import { ActionButton } from "./ActionButton";
import { ErrorLine } from "./Callout";

/** Who waits for the design (the LoftFlow's Design step): how many UI tickets before Start delivery (on a standalone
 *  ticket's own card, "This ticket"), which ones once it started. "#41 and #42 wait for your design approval". */
export function designWaiting(tickets: string[], started: boolean, standalone = false): string {
  const one = tickets.length === 1;
  const who = started ? (one ? tickets[0] : `${tickets.slice(0, -1).join(", ")} and ${tickets[tickets.length - 1]}`) : standalone ? "This ticket" : `${tickets.length} UI ticket${one ? "" : "s"}`;
  return `${who} ${one ? "waits" : "wait"} for your design approval`;
}

/** What a card says of UI tickets waiting for the design: who, then when they start. */
export function designWaitText(tickets: string[], started: boolean, standalone = false): string {
  const then = tickets.length === 1 ? "It starts once you approve the mockup in the UI grill." : "They start once you approve the mockups in the UI grill.";
  return `${designWaiting(tickets, started, standalone)}. ${then}`;
}

/** The line under Start delivery (or a started Delivery) while its UI tickets wait for the design, with a UI grill button
 *  that starts `/grill-ui #<spec>` on the project's Designer until that grill starts. */
export function DesignWait({ wait, spec, started, standalone = false, className, showButton = true }: { wait: Wait; spec?: number | null; started: boolean; standalone?: boolean; className?: string; showButton?: boolean }) {
  const grill = useAction();
  const [sent, setSent] = useState(false);
  const designer = wait.designer;
  return (
    <div className={cx("flex flex-wrap items-center gap-x-3 gap-y-2", className)} data-design-wait>
      <span className="min-w-0 flex-1 basis-60 text-[12.5px] text-fg-2">{designWaitText(wait.tickets, started, standalone)}</span>
      {showButton && designer && spec && !sent && (
        <ActionButton
          variant="secondary"
          className="text-[12.5px]"
          icon={<Palette className="size-3.5" />}
          pending={grill.busy}
          pendingLabel="Starting…"
          title={`Starts ${designer.agent_name}'s UI grill on #${spec}`}
          onClick={() => grill.run(async () => {
            const r = await api.uiGrillStart(designer.agent_id, `#${spec}`);
            if (r.busy) throw new Error(`${designer.agent_name} is in another grill: press UI grill again once it ends.`);
            setSent(true);
          })}
        >
          UI grill
        </ActionButton>
      )}
      {sent && designer && (
        <Link to={`/agents/${designer.agent_id}`} className="text-[12.5px] text-accent hover:underline">
          UI grill started · open {designer.agent_name}'s chat
        </Link>
      )}
      <ErrorLine error={grill.error} className="basis-full" />
    </div>
  );
}
