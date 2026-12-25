import { createContext, useContext, useId, useMemo, useState } from "react";
import { AlertTriangle, ChevronRight, GitMerge, GitPullRequest } from "lucide-react";
import { api, type PullRequest } from "../../lib/api";
import { cx } from "../../lib/format";
import { mergeOrder, namedPrs, refLabel, type MergeRow } from "../../lib/prRefs";
import { isOpen, mergeability, type Tone } from "../../lib/mergeability";
import { relTime } from "../../lib/time";
import { useAction } from "../../lib/useAction";
import { ActionButton } from "../../components/ActionButton";
import { Callout } from "../../components/Callout";
import { Checks, METHOD_LABEL, MetaLine, PullRequestCard, StateBadge, Verdicts, WorkflowsCallout, mergeMethod, mergeTitle, useCatchUp } from "./PullRequestCard";

/** Every tracked pull request, live, for the messages that name them. */
export const PrsContext = createContext<PullRequest[]>([]);

/** The cards for the tracked pull requests `text` names (see namedPrs); nothing when it names none. */
export function MessagePrs({ text, project, className }: { text: string; project: string; className?: string }) {
  const all = useContext(PrsContext);
  const prs = useMemo(() => namedPrs(text, project.trim(), all), [text, project, all]);
  return prs.length ? <div className={className}><TaggedPrs prs={prs} project={project.trim()} /></div> : null;
}

/** The pull requests a message names: one PR's full card, or several as one merge-order card. */
export function TaggedPrs({ prs, project }: { prs: PullRequest[]; project: string }) {
  const doneId = useId();
  if (!prs.length) return null;
  if (prs.length === 1) return <PullRequestCard pr={prs[0]} />;
  const rows = mergeOrder(prs);
  const open = rows.filter((r) => isOpen(r.pr));
  const done = rows.filter((r) => !isOpen(r.pr));
  const row = (r: MergeRow, i?: number) => <Row key={r.pr.id} row={r} position={i === undefined ? null : i + 1} label={refLabel(r.pr, prs, project)} />;
  return (
    <div className="overflow-hidden rounded-2xl border border-line-strong bg-ink-900/80">
      <div className="flex items-center gap-2 px-4 py-2.5 text-[13px] font-medium">
        <GitPullRequest className="size-3.5 text-fg-3" /> Pull requests
        <span className="font-mono text-[11px] font-normal text-fg-3">{prs.length}</span>
      </div>
      <div className="divide-y divide-line border-t border-line">
        {open.map((r, i) => row(r, i))}
        {open.length > 0 && done.length > 0 ? (
          <div role="group" aria-labelledby={doneId}>
            <div id={doneId} className="eyebrow px-4 pt-2.5">Merged and closed</div>
            <div className="divide-y divide-line">{done.map((r) => row(r))}</div>
          </div>
        ) : done.map((r) => row(r))}
      </div>
    </div>
  );
}

// Line 2's label: fg-2 when it only waits, else in its tone.
const LABEL_TONE: Record<Tone, string> = { good: "text-good", warn: "text-warn", bad: "text-bad", muted: "text-fg-2", merged: "text-merged" };

/** "1st", "2nd", "3rd", "11th". */
function ordinal(n: number) {
  const s = n % 100 >= 11 && n % 100 <= 13 ? "th" : ({ 1: "st", 2: "nd", 3: "rd" } as Record<number, string>)[n % 10] ?? "th";
  return `${n}${s}`;
}

/**
 * One PR of the merge order: its position (open ones), title and, when open, what holds it, checks, verdicts and
 * Merge. Opening it adds only what the row doesn't show.
 */
function Row({ row: { pr, after }, position, label }: { row: MergeRow; position: number | null; label: string }) {
  const [open, setOpen] = useState(false);
  const [confirming, setConfirming] = useState(false);
  const merging = useAction();
  const m = mergeability(pr, after);
  const method = mergeMethod(pr);
  const live = isOpen(pr);
  useCatchUp(pr);

  const merge = () => merging.run(async () => {
    await api.mergePullRequest(pr.id);
    setConfirming(false);
  });

  const detail = !live ? null : m.icon === "ready"
    ? `No conflicts with ${pr.base_ref || "the base branch"}. ${METHOD_LABEL[method] ?? method} is this project's merge method.`
    : m.detail;

  return (
    <div className="px-4 py-2.5">
      <button
        className="flex w-full min-w-0 items-center gap-2 text-left"
        onClick={() => setOpen((o) => !o)}
        aria-expanded={open}
        aria-label={`${open ? "Hide" : "Show"} pull request ${label}${position ? `, ${ordinal(position)} to merge` : ""}`}
      >
        <span className="w-3.5 shrink-0 text-right font-mono text-[11px] tabular-nums text-fg-2">{position}</span>
        <ChevronRight className={cx("size-3.5 shrink-0 text-fg-3 transition", open && "rotate-90")} />
        <span className="shrink-0"><StateBadge pr={pr} /></span>
        <span className={cx("shrink-0 font-mono text-[11px]", live ? "text-fg-3" : "text-fg-2")}>{label}</span>
        <span className={cx("min-w-0 truncate text-[13px]", !live && "text-fg-2")}>{pr.title || `Pull request #${pr.number}`}</span>
      </button>
      {live && (
        <div className="mt-1.5 flex flex-wrap items-center gap-2.5 pl-11">
          {after && m.icon !== "stacked" && <span className="text-[12.5px] text-fg-2">After #{after}</span>}
          {m.icon !== "ready" && <span className={cx("text-[12.5px]", LABEL_TONE[m.tone])}>{m.label}</span>}
          <Checks checks={pr.checks} />
          <Verdicts labels={pr.labels} />
          {confirming ? (
            <span className="ml-auto flex items-center gap-1.5">
              <button className="btn-ghost" onClick={() => setConfirming(false)} disabled={merging.busy}>Cancel</button>
              <ActionButton
                variant="bare"
                className="gap-1.5 rounded-full bg-merged px-3 py-1 text-[12.5px] font-medium text-ink-950 transition hover:brightness-110"
                onClick={merge}
                pending={merging.busy}
                pendingLabel="Merging…"
                aria-label={`Confirm ${method} of ${label}`}
                icon={<GitMerge className="size-3.5" />}
              >
                Confirm {method}
              </ActionButton>
            </span>
          ) : (
            <button
              className="ml-auto inline-flex h-[26px] items-center gap-1.5 rounded-full bg-accent px-3 text-[12.5px] font-medium text-ink-950 transition hover:brightness-110 disabled:bg-ink-700 disabled:text-fg-3 disabled:opacity-50"
              onClick={() => setConfirming(true)}
              disabled={!m.canMerge}
              title={m.canMerge ? mergeTitle(pr) : m.label}
              aria-label={`Merge ${label}`}
            >
              <GitMerge className="size-3.5" /> Merge
            </button>
          )}
        </div>
      )}
      {merging.error && <div className="mt-1 pl-11 text-[11.5px] text-bad">{merging.error}</div>}
      {open && (
        <div className="mt-2.5 space-y-1.5 border-t border-dashed border-line pt-2.5 sm:ml-11">
          {pr.state === "merged" && (
            <div className="font-mono text-[11px] text-merged">
              Merged{pr.merged_by && ` by ${pr.merged_by}`}{pr.merged_at && ` · ${relTime(pr.merged_at)}`}
            </div>
          )}
          {pr.state === "closed" && pr.closed_at && <div className="font-mono text-[11px] text-fg-2">Closed {relTime(pr.closed_at)}</div>}
          <MetaLine pr={pr} wrap>
            <a href={pr.url} target="_blank" rel="noopener noreferrer" className="text-accent hover:underline">Open on GitHub ↗</a>
          </MetaLine>
          {detail && <div className="text-[11.5px] text-fg-3">{detail}</div>}
          {live && pr.changes_workflows && <WorkflowsCallout />}
          {pr.error && <Callout tone="bad" icon={<AlertTriangle />}>{pr.error}</Callout>}
        </div>
      )}
    </div>
  );
}
