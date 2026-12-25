import { Users } from "lucide-react";
import { Callout } from "./Callout";
import { ActionButton } from "./ActionButton";
import { groupChoiceText } from "../lib/startDelivery";

/** Start delivery's question when agents of more than one group work in the project and nobody planned it: which group
 *  delivers it. A button per group starts it with that group (its Lead and Devs build, its reviewers check); Cancel
 *  changes nothing. Focus goes to the first group when it opens. `named` names the spec when it isn't the one on screen
 *  (Start … first); `plain` drops the box, for a choice shown inside another callout. */
export function GroupChoice({ project, groups, what, named, plain, picked, pending, onPick, onCancel }: { project: string; groups: string[]; what: "spec" | "ticket"; named?: string; plain?: boolean; picked: string | null; pending: boolean; onPick: (group: string) => void; onCancel: () => void }) {
  const text = groupChoiceText(project, groups, what, named);
  const [before, after] = named ? [text.slice(0, text.indexOf(named)), text.slice(text.indexOf(named) + named.length)] : [text, ""];
  const choice = (
    <div className="space-y-2" data-group-choice>
      <div>
        {before}
        {named && <span className="font-mono text-fg">{named}</span>}
        {after}
      </div>
      <div className="flex flex-wrap gap-2">
        {groups.map((g, i) => (
          <ActionButton key={g} variant="secondary" className="text-[12px]" autoFocus={i === 0} pending={pending && picked === g} pendingLabel={<span>Starting with <span className="font-mono">{g}</span>…</span>} disabled={pending} onClick={() => onPick(g)} data-group={g}>
            <span className="font-mono">{g}</span>
          </ActionButton>
        ))}
        <button className="btn text-[12px]" disabled={pending} onClick={onCancel}>Cancel</button>
      </div>
    </div>
  );
  return plain ? choice : <Callout tone="accent" icon={<Users />}>{choice}</Callout>;
}
