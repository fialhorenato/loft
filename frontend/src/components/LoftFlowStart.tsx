import { useState } from "react";
import { Link } from "react-router";
import { TEMPLATES, designWords, type FlowRole, type FlowStep, type LoftFlowView, type Template } from "../lib/loftflow";
import { cx } from "../lib/format";
import { errorText } from "../lib/useAction";
import { Sticker } from "./Sticker";
import { RunIndicator } from "./RunTimer";

/** The start screen's templates (#1033): each with its flow drawn small and where design happens in it (#1049),
 *  stacked picture over text at every width, side by side once the card is wide enough for three (by the card's
 *  width, not the window's: beside Project settings' list it's narrower). The one the flow is now is marked. */
export function Templates({ current, role, onPick }: { current: string | null; role: (r: string) => FlowRole; onPick: (t: Template) => void }) {
  return (
    <div className="@container">
      <h3 className="text-[16px] font-medium leading-tight">How should tickets travel?</h3>
      <p className="mt-1 text-[12.5px] text-fg-3">Pick a flow to start from. You can change anything later by tapping it. It uses the agents already on your team.</p>
      <ul className="mt-3 grid grid-cols-1 gap-3 @2xl:grid-cols-3">
        {TEMPLATES.map((t) => (
          <li key={t.name}>
            <button
              type="button"
              aria-pressed={current === t.name}
              onClick={() => onPick(t)}
              className={cx(
                "flex size-full flex-col gap-2.5 rounded-2xl border bg-ink-850 p-3 text-left transition-colors hover:bg-ink-800 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent sm:p-4",
                current === t.name ? "border-accent" : "border-line",
              )}
            >
              <Mini steps={t.steps} role={role} />
              <span className="min-w-0 flex-1">
                <span className="flex flex-wrap items-center justify-between gap-x-2 gap-y-1 text-[15px] font-medium text-fg">
                  {t.name}
                  {t.badge && <span className="chip shrink-0 whitespace-nowrap">{t.badge}</span>}
                </span>
                <span className="mt-0.5 block text-[13px] text-fg-2">{t.does}</span>
                <span className="mt-3 flex items-baseline gap-2 border-t border-line pt-3 text-[12.5px] leading-[1.45] text-fg-2">
                  <span className="eyebrow shrink-0">Design</span>
                  <span className="min-w-0">{designWords(t.steps)}</span>
                </span>
              </span>
            </button>
          </li>
        ))}
      </ul>
    </div>
  );
}

/** A flow drawn small: the stickers of each step that runs, joined by arrows, and the loop back to the Dev. */
function Mini({ steps, role }: { steps: FlowStep[]; role: (r: string) => FlowRole }) {
  return (
    <span aria-hidden className="relative flex min-h-[92px] shrink-0 items-center justify-center gap-1.5 rounded-xl bg-ink-900 px-2.5 pb-6 pt-2 sm:min-h-[112px]">
      {steps.filter((s) => s.on).map((s, i) => (
        <span key={i} className="flex items-center gap-1.5">
          {i > 0 && <span className="text-[12px] text-fg-3">→</span>}
          <span className="flex flex-col gap-[3px]">
            {s.roles.map((r) => {
              const a = role(r.role).agent;
              return a ? <Sticker key={r.role} avatar={a.avatar} size={20} /> : <span key={r.role} className="size-5 rounded-full border border-dashed border-fg-3/60" />;
            })}
          </span>
        </span>
      ))}
      <span className="absolute inset-x-1 bottom-1.5 whitespace-nowrap text-center font-mono text-[10px] text-bad">↩ back to the Dev</span>
    </span>
  );
}

/** Where the Lead's draft stands: sent and drafting (since `since`), or it stopped without one. */
export type Drafting = { lead: NonNullable<LoftFlowView["lead"]>; since: string; before: number | null; failed?: string };

/** "Describe how you want work checked": the words go to the project's Lead, who drafts the flow. A project with no Lead
 *  says so; the templates stay. */
export function Describe({ lead, start, drafting, onSend }: { lead: LoftFlowView["lead"]; start: boolean; drafting: Drafting | null; onSend: (text: string) => Promise<void> }) {
  const [text, setText] = useState("");
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  if (!lead) {
    return <p className="text-[12.5px] text-fg-3">This project has no Lead to draft a flow from your words. {start ? "Pick a template" : "Pick a template or tap the flow"} to change it.</p>;
  }
  const working = busy || (!!drafting && !drafting.failed);
  const send = () => {
    if (!text.trim() || working) return;
    setBusy(true);
    setErr(null);
    onSend(text.trim())
      .then(() => setText(""))
      .catch((e) => setErr(errorText(e)))
      .finally(() => setBusy(false));
  };
  return (
    <div className="space-y-2.5">
      {start && <div className="eyebrow flex items-center gap-3 before:flex-1 before:border-t before:border-line after:flex-1 after:border-t after:border-line">or describe it</div>}
      <label className="flex items-start gap-2.5 rounded-xl border border-line-strong bg-ink-850 px-3 py-2 focus-within:border-accent/60 focus-within:ring-2 focus-within:ring-accent/15">
        <Sticker avatar={lead.avatar} lead size={24} />
        <span className="sr-only">Describe how you want work checked</span>
        <textarea
          value={text}
          rows={start ? 3 : 2}
          disabled={working}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={(e) => e.key === "Enter" && (e.metaKey || e.ctrlKey) && send()}
          placeholder={start ? "e.g. Check the design first, and have Security look only at login and payments." : "Describe a change, like “Security only for login tickets”"}
          className="min-w-0 flex-1 resize-none bg-transparent text-[13.5px] leading-normal text-fg outline-none placeholder:text-fg-3 disabled:opacity-60 max-sm:min-h-[3lh]"
        />
      </label>
      <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
        <button type="button" className={cx("btn-primary", busy && "animate-breathe disabled:opacity-100")} disabled={!text.trim() || working} aria-busy={busy} onClick={send}>
          Draft my flow
        </button>
        <span className="text-[12px] text-fg-3">{lead.name} drafts it. Nothing changes until you approve it.</span>
      </div>
      {err && <p role="alert" className="text-[12.5px] text-bad [overflow-wrap:anywhere]">Couldn't send it to {lead.name}: {err}</p>}
      {drafting?.failed && (
        <p role="alert" className="text-[12.5px] text-bad [overflow-wrap:anywhere]">
          {drafting.failed} <Link to={`/agents/${drafting.lead.id}`} className="text-accent hover:underline">Open {drafting.lead.name}'s chat</Link>
        </p>
      )}
    </div>
  );
}

/** Over the graph while the Lead drafts: its sticker and the run line, so the wait never looks frozen. On a phone the
 *  sentence wraps under the clock instead of being cut. */
export function DraftingLine({ drafting }: { drafting: Drafting }) {
  return (
    <div data-drafting className="flex items-center gap-2.5 rounded-2xl border border-line bg-ink-850 px-4 py-1.5">
      <Sticker avatar={drafting.lead.avatar} lead size={24} />
      <RunIndicator running wrap startedAt={drafting.since} status={`${drafting.lead.name} is drafting your flow…`} />
    </div>
  );
}
