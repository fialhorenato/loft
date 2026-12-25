import { useEffect, useRef, useState } from "react";
import { Link } from "react-router";
import { CircleDot, Play } from "lucide-react";
import { api, type IssueDelivery, type Task } from "../../lib/api";
import { useTasks } from "../../hooks/lists";
import { issueIds } from "../../lib/issueLinks";
import { isDeliverableSpec } from "../../lib/standaloneTicket";
import { isSpec, specProgress } from "../../lib/issueOrder";
import { githubProgress, ownerFact, specOwner } from "../../lib/specViews";
import { startDeliveryLabel, startGroups, startStep } from "../../lib/startDelivery";
import { taskStatus, toneText } from "../../lib/taskStatus";
import { useAction } from "../../lib/useAction";
import { useIssueClick } from "../../lib/openIssue";
import { cx } from "../../lib/format";
import { ActionButton } from "../../components/ActionButton";
import { ErrorLine } from "../../components/Callout";
import { DesignWait } from "../../components/DesignWait";
import { StartWarning } from "../../components/StartWarning";
import { GroupChoice } from "../../components/GroupChoice";
import { TaskStatus } from "../../components/TaskStatus";

/** The cards for the Loft issues `text` links to (`/issues/<id>`); a link to an issue Loft doesn't list gets none. */
export function MessageIssues({ text, className }: { text: string; className?: string }) {
  const ids = issueIds(text);
  // Only a message that links an issue reads the issue list.
  return ids.length ? <LinkedIssues ids={ids} className={className} /> : null;
}

function LinkedIssues({ ids, className }: { ids: string[]; className?: string }) {
  const all = useTasks().items;
  const found = ids.map((id) => all?.find((t) => t.id === id)).filter((t): t is Task => !!t);
  return found.length ? <div className={cx("grid gap-2", className)}>{found.map((t) => <IssueCard key={t.id} task={t} all={all ?? []} />)}</div> : null;
}

/** A Loft issue as a card, like pull request cards: status, spec or ticket, title, project, a spec's ticket count or a
 *  ticket's parent, and Start delivery on a spec waiting for one (the issue page's action: it asks which group delivers
 *  it when agents of more than one group work in the project, then warns of tickets that wait). A spec someone else owns
 *  says who delivers it and counts its tickets on GitHub, with no Start; one with no Owner says it's open to the team. The card opens the issue. */
export function IssueCard({ task: t, all }: { task: Task; all: Task[] }) {
  const spec = isSpec(t);
  const deliverable = isDeliverableSpec(t);
  const [d, setD] = useState<IssueDelivery | null | undefined>(undefined);
  // What Start asks before it starts: which group delivers it, then whether to start with tickets that wait.
  const [ask, setAsk] = useState<"group" | "warn" | null>(null);
  const [group, setGroup] = useState<string | null>(null);
  // Cancel on the group choice hands focus back to Start delivery.
  const startRef = useRef<HTMLButtonElement>(null);
  const [refocus, setRefocus] = useState(0);
  useEffect(() => {
    if (refocus) startRef.current?.focus();
  }, [refocus]);
  const start = useAction();
  const onClick = useIssueClick(t.id);
  useEffect(() => {
    if (deliverable) api.issueDelivery(t.id).then(setD).catch(() => setD(null));
  }, [t.id, deliverable]);
  // As the issue page and the Specs list count them: the Delivery's tickets, else GitHub's sub-issues, else its Loft
  // children. Worded as on iOS: "2 of 5 tickets done".
  const tickets = d?.tickets?.length ? d.tickets : undefined;
  const owner = specOwner(d);
  const other = owner?.kind === "other" ? owner : null;
  const onGithub = other && d?.github_tickets ? githubProgress(other.login, d.github_tickets) : null;
  const progress = !spec ? null : onGithub ? { done: onGithub.done, total: onGithub.total } : tickets ? { done: tickets.filter((x) => x.state === "closed").length, total: tickets.length } : specProgress(t, all);
  const parent = !spec && t.parent_id ? all.find((x) => x.id === t.parent_id) : undefined;
  const relation = progress?.total ? `${progress.done} of ${progress.total} ticket${progress.total === 1 ? "" : "s"} done` : parent ? `Part of ${parent.title}` : null;
  const facts = [t.project || null, ownerFact(owner), relation].filter(Boolean).join(" · ");
  const waiting = deliverable && d !== undefined && !d?.started && !other;
  const groups = startGroups(d);
  const go = (g = group) => {
    // The group choice stays open while it starts, its group breathing.
    setAsk((was) => (was === "group" ? was : null));
    start.run(async () => {
      try {
        setD(await api.startIssueDelivery(t.id, g ?? undefined));
      } finally {
        setAsk(null);
      }
    });
  };
  const next = (g: string | null) => {
    setGroup(g);
    const step = startStep(d, g);
    if (step === "start") go(g);
    else setAsk(step);
  };
  return (
    <div className="relative rounded-2xl border border-line-strong bg-ink-900/80 px-4 py-3" data-issue-card={t.id}>
      <div className="flex flex-wrap items-center gap-x-2 gap-y-1 font-mono text-[11px]">
        <CircleDot className={cx("size-3.5", toneText(taskStatus(t.status).tone))} />
        <TaskStatus status={t.status} />
        <span className="text-fg-3">{spec ? "Spec" : "Ticket"}</span>
        {t.github && <span className="text-fg-3">{t.github.repo}#{t.github.number}</span>}
      </div>
      <Link to={`/issues/${t.id}`} onClick={onClick} className="mt-1 block text-[14px] font-medium text-fg after:absolute after:inset-0 after:content-[''] hover:underline">
        {t.title || "Untitled"}
      </Link>
      {facts && <div className="mt-0.5 text-[12.5px] text-fg-3">{facts}</div>}
      {waiting && !ask && (
        <ActionButton
          ref={startRef}
          className="relative z-10 mt-2.5"
          icon={<Play className="size-3.5" />}
          pending={start.busy}
          pendingLabel={startDeliveryLabel(true)}
          onClick={() => next(null)}
        >
          {startDeliveryLabel(false)}
        </ActionButton>
      )}
      {d?.design_wait && !other && (
        <div className="relative z-10 mt-2.5">
          <DesignWait wait={d.design_wait} spec={t.github?.number} started={!!d.started} />
        </div>
      )}
      {waiting && ask === "group" && groups && (
        <div className="relative z-10 mt-2.5">
          <GroupChoice
            project={t.project}
            groups={groups}
            what={spec ? "spec" : "ticket"}
            picked={group}
            pending={start.busy}
            onPick={next}
            onCancel={() => {
              setAsk(null);
              setRefocus((n) => n + 1);
            }}
          />
        </div>
      )}
      {waiting && ask === "warn" && !!d?.waits_on?.length && (
        <div className="relative z-10">
          <StartWarning waits={d.waits_on} onStart={() => go()} startPending={start.busy} onCancel={() => setAsk(null)} onStarted={() => api.issueDelivery(t.id).then(setD).catch(() => {})} />
        </div>
      )}
      {start.error && <div className="relative z-10"><ErrorLine error={start.error} /></div>}
    </div>
  );
}
