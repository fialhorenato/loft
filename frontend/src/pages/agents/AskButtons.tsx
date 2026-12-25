import { useState } from "react";
import { Check, Sparkles } from "lucide-react";
import { ActionButton } from "../../components/ActionButton";
import { ErrorLine } from "../../components/Callout";
import { useAction } from "../../lib/useAction";
import { cx } from "../../lib/format";
import type { AskQuestion } from "../../lib/askUser";

/** An `ask_user` question's answers, as buttons under the agent's message in the grill round's style, the
 * recommended one marked. A tap sends its label as your reply; once answered, tapped or typed, they're disabled and
 * the chosen one is marked. A reply taken back out of the queue opens them again. */
export function AskButtons({ q, chosen, onAnswer }: { q: AskQuestion; chosen?: string; onAnswer: (label: string) => Promise<unknown> }) {
  const sending = useAction();
  // The label tapped here, while it's being sent; then the reply in the chat says which was chosen.
  const [tapped, setTapped] = useState<string | null>(null);
  const pick = chosen ?? (sending.busy ? tapped : null);
  const done = q.answered || !!chosen;
  const tap = (label: string) => {
    setTapped(label);
    void sending.run(() => onAnswer(label));
  };
  return (
    <div className="mt-2" role="group" aria-label="Answers">
      <div className="flex flex-wrap gap-2">
        {q.options.map((o) => {
          const picked = o.label === pick;
          return (
            <ActionButton
              key={o.label}
              variant="secondary"
              className={cx("max-w-full text-[12.5px]", picked && done && "border-good/40 text-good disabled:opacity-100", o.recommended && !done && "border-accent/40")}
              icon={picked && done ? <Check className="size-3.5" /> : o.recommended ? <Sparkles className="size-3.5 text-accent" /> : undefined}
              pending={sending.busy && picked}
              disabled={done || sending.busy}
              onClick={() => tap(o.label)}
              title={o.recommended ? `Recommended · send “${o.label}”` : `Send “${o.label}”`}
              aria-pressed={picked && done}
            >
              <span className="truncate">{o.label}</span>
              {o.recommended && <span className="sr-only">(recommended)</span>}
            </ActionButton>
          );
        })}
      </div>
      <ErrorLine error={sending.error} className="mt-1.5" />
    </div>
  );
}
