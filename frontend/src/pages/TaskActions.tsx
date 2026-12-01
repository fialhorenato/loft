import { useCallback, useEffect, useId, useRef, useState, type ReactNode } from "react";
import { Link, useNavigate } from "react-router";
import { ArrowUp, Check, Clock, CloudUpload, ExternalLink, Eye, Link2, Pause, Pencil, Play, RotateCcw, Trash2, TriangleAlert, UserRound, UserRoundPlus, X } from "lucide-react";
import { api, roleLabel, type Agent, type IssueDelivery, type Task } from "../lib/api";
import { cx } from "../lib/format";
import { ticketState } from "../lib/specViews";
import { ConfirmDialog, Dialog } from "../components/Dialog";
import { isSpec } from "../lib/issueOrder";
import { useAutoGrow } from "../lib/autoGrow";
import { atQuery, insertMention, mentionedIn, mentionGroups } from "../lib/mentionPicker";
import { issuePickerOrder, outsideWarning, projectChoices, projectsOf } from "../lib/team";
import { MentionMenu } from "../components/MentionMenu";
import { ActionButton } from "../components/ActionButton";
import { StartWarning } from "../components/StartWarning";
import { Toggle, WorkflowLine } from "../components/WorkflowWarnings";
import { Callout, ErrorLine, ResultLine } from "../components/Callout";
import { actionsMinutes, barSegments, ciWait, deliveryButtons, deliveryHeader, deliveryStateLine, firstSentence, ticketRows, type DeliveryTone, type Segment } from "../lib/deliveryState";
import { Sticker } from "../components/Sticker";
import { useNow } from "../lib/useNow";
import { useServerEvents, type ServerEvent } from "../lib/events";
import { latestOnly } from "../lib/latest";
import { startDeliveryLabel } from "../lib/startDelivery";
import { useAction } from "../lib/useAction";

const ACTIVE = ["in_progress", "blocked", "waiting_approval"];
const FINISHED = ["done", "failed", "cancelled"];
/** Stopped with a reason: Send to… hands it to an agent again, with the reason. */
const STUCK = ["blocked", "failed"];

function AgentSelect({ agents, value, onChange, placeholder }: { agents: Agent[]; value: string; onChange: (v: string) => void; placeholder: string }) {
  return (
    <select value={value} onChange={(e) => onChange(e.target.value)} className="w-full rounded-xl border border-line-strong bg-ink-850 px-3 py-2 text-[13px]">
      <option value="">{placeholder}</option>
      {agents.map((a) => <option key={a.id} value={a.id}>{a.name} · {roleLabel(a.role)}</option>)}
    </select>
  );
}

const FIELD = "w-full rounded-xl border border-line-strong bg-ink-850 px-3 py-2 text-[13px] outline-none placeholder:text-fg-3";

/** Labels typed as a comma-separated list, as GitHub names them. */
export const parseLabels = (s: string) => s.split(",").map((l) => l.trim()).filter(Boolean);

/** The issue fields shared by New and Edit: description, labels and owner. */
function IssueFields({ description, setDescription, labels, setLabels, owner, setOwner }: {
  description: string; setDescription: (v: string) => void;
  labels: string; setLabels: (v: string) => void;
  owner: string; setOwner: (v: string) => void;
}) {
  return (
    <>
      <textarea value={description} onChange={(e) => setDescription(e.target.value)} rows={5} placeholder="Description, in Markdown (optional)" className={cx(FIELD, "resize-y font-mono text-[12.5px]")} aria-label="Description" />
      <div className="flex gap-2">
        <input value={labels} onChange={(e) => setLabels(e.target.value)} placeholder="Labels, comma-separated" className={FIELD} aria-label="Labels" />
        <input value={owner} onChange={(e) => setOwner(e.target.value)} placeholder="Owner (GitHub login)" className={cx(FIELD, "font-mono")} aria-label="Owner" spellCheck={false} autoCapitalize="off" />
      </div>
    </>
  );
}

/** Edit a task's title, description, labels and owner. */
function EditDialog({ task: t, projects, onClose }: { task: Task; projects: string[]; onClose: () => void }) {
  const [title, setTitle] = useState(t.title);
  const [description, setDescription] = useState(t.description);
  const [labels, setLabels] = useState(t.labels.join(", "));
  const [owner, setOwner] = useState(t.owner);
  const [project, setProject] = useState(t.project);
  const save = useAction();
  return (
    <Dialog title="Edit Loft issue" onClose={onClose} className="space-y-4 p-5">
      <h3 className="text-[15px] font-medium">Edit Loft issue</h3>
      <input autoFocus value={title} onChange={(e) => setTitle(e.target.value)} placeholder="Title" className={FIELD} aria-label="Title" />
      <IssueFields {...{ description, setDescription, labels, setLabels, owner, setOwner }} />
      {/* Mirrored issues stay on their repo. */}
      {!t.github && (
        <>
          <input list="edit-projects" value={project} onChange={(e) => setProject(e.target.value)} placeholder="Project (its GitHub repo is where Publish goes)" className={FIELD} aria-label="Project" />
          <datalist id="edit-projects">{projects.map((p) => <option key={p} value={p} />)}</datalist>
        </>
      )}
      {ACTIVE.includes(t.status) && <p className="text-[12px] text-fg-3">The agent already has the old description: message it if the work changes.</p>}
      <div className="flex justify-end gap-2">
        <button className="btn-ghost" onClick={onClose}>Cancel</button>
        <ActionButton
          pending={save.busy}
          pendingLabel="Saving…"
          disabled={!title.trim()}
          onClick={() => save.run(async () => {
            await api.updateTask(t.id, { title: title.trim(), description, labels: parseLabels(labels), owner: owner.trim() || null, project: project.trim() });
            onClose();
          })}
        >
          Save
        </ActionButton>
      </div>
      <ErrorLine error={save.error} />
    </Dialog>
  );
}

/** Why an open Loft-only issue can't be published yet, or null when it can. `repo` is its project's GitHub repo. */
export function publishBlocked(t: { project: string }, repo: string | undefined): string | null {
  if (!t.project.trim()) return "Pick a project first";
  if (!repo) return "This project has no GitHub repo";
  return null;
}

/** On an open issue nobody is working on: pick an agent and hand it over, from the issue itself. */
export function HandOffCard({ task: t, agents }: { task: Task; agents: Agent[] }) {
  // The agents working in its project first, Devs first: they're on its repo and build.
  const has = (a: Agent) => projectsOf(a).includes(t.project);
  const sorted = issuePickerOrder(agents, t.project);
  const [agentId, setAgentId] = useState(sorted[0]?.id ?? "");
  const start = useAction();
  return (
    <section className="rounded-2xl border border-accent/25 bg-accent/[0.05] p-4">
      <div className="flex flex-wrap items-center gap-3">
        <div className="min-w-0 flex-1">
          <div className="text-[14px]">Hand this issue to an agent</div>
          <div className="mt-0.5 text-[12.5px] text-fg-3">
            {t.github ? `It works from #${t.github.number}'s text and reports progress here; GitHub keeps the title, labels and state.` : "It gets the description and reports progress here."}
          </div>
        </div>
        <select value={agentId} onChange={(e) => setAgentId(e.target.value)} className="chip bg-ink-850 text-[12px]" aria-label="Agent to hand it to">
          {sorted.map((a) => <option key={a.id} value={a.id}>{a.name}{has(a) ? "" : ` · ${a.project || "no project"}`}</option>)}
        </select>
        <ActionButton icon={<Play className="size-3 fill-current" />} pending={start.busy} pendingLabel="Starting…" disabled={!agentId} onClick={() => start.run(() => api.runTask(t.id, agentId))}>
          Start
        </ActionButton>
      </div>
      <ErrorLine error={start.error} className="mt-2" />
    </section>
  );
}

/** The issue's Delivery, loaded once and again whenever the server says it changed (here, on another device,
 *  or from Loft moving it on), so the card stays live. Only the newest load or action answer is shown, and
 *  nothing after unmount: one Resume saves the Delivery several times, and an older answer mustn't land last.
 *  A burst of events makes one reload, 150 ms after the last. */
function useIssueDelivery(t: Task) {
  const [d, setD] = useState<IssueDelivery | null>(null);
  const [latest] = useState(() => latestOnly<IssueDelivery | null>(setD));
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  const reload = useCallback(() => latest.load(api.issueDelivery(t.id)), [t.id, latest]);
  useEffect(() => {
    latest.start();
    reload();
    return () => {
      clearTimeout(timer.current);
      latest.stop();
    };
  }, [latest, reload]);
  const repo = t.github?.repo.toLowerCase();
  const number = t.github?.number;
  // A Loft issue's Delivery is numbered in its project (`loft:<project>`): any of the project's reloads it.
  const local = t.github ? null : `loft:${t.project.trim()}`;
  useServerEvents(
    useCallback(
      (e: ServerEvent) => {
        if (e.type !== "delivery" || (local ? e.repo !== local : e.repo.toLowerCase() !== repo || e.spec !== number)) return;
        clearTimeout(timer.current);
        timer.current = setTimeout(reload, 150);
      },
      [repo, number, local, reload],
    ),
  );
  return [d, latest.set, reload] as const;
}

const TONE_CARD: Record<DeliveryTone, string> = {
  running: "border-accent/25 bg-accent/[0.04]",
  ci: "border-accent/25 bg-accent/[0.04]",
  final: "border-accent/25 bg-accent/[0.04]",
  stalled: "border-bad/25 bg-bad/[0.04]",
  paused: "border-fg-3/25 bg-fg-3/[0.04]",
  needs_you: "border-warn/25 bg-warn/[0.04]",
  done: "border-good/25 bg-good/[0.04]",
};
const TONE_FG: Record<DeliveryTone, string> = { running: "text-accent", ci: "text-accent", final: "text-accent", stalled: "text-bad", paused: "text-fg-3", needs_you: "text-warn", done: "text-good" };
const TONE_TINT: Record<DeliveryTone, string> = { running: "bg-accent/15", ci: "bg-accent/15", final: "bg-accent/15", stalled: "bg-bad/15", paused: "bg-fg-3/15", needs_you: "bg-warn/15", done: "bg-good/15" };

function ToneIcon({ tone }: { tone: DeliveryTone }) {
  const icon = {
    running: <span className="size-2 rounded-full bg-accent motion-safe:animate-[pulse-soft_1.8s_ease-in-out_infinite]" />,
    ci: <Clock className="size-3.5" />,
    stalled: <TriangleAlert className="size-3.5" />,
    paused: <Pause className="size-3" />,
    needs_you: <UserRound className="size-3.5" />,
    final: <Eye className="size-3.5" />,
    done: <Check className="size-3.5" />,
  }[tone];
  return <span className={cx("grid size-[26px] shrink-0 place-items-center rounded-full", TONE_TINT[tone], TONE_FG[tone])}>{icon}</span>;
}

/** A started Delivery card's frame: its title is the state (Waiting for CI adds how long, linked to the checks), the
 *  reason under it, the button the server allows on the right, then the last action's result and the rest. */
function StartedCard({ d, a, rowsWait = false, children }: { d: IssueDelivery; a: ReturnType<typeof useDeliveryActions>; rowsWait?: boolean; children?: ReactNode }) {
  const line = deliveryStateLine(d);
  const now = useNow(30_000, line?.tone === "ci");
  if (!line) return null;
  const { title, reason: said } = deliveryHeader(line);
  // A spec's rows say what each running ticket waits on.
  const reason = rowsWait && line.tone === "running" ? "" : said;
  const since = line.tone === "ci" ? ciWait(d, now) : null;
  return (
    <section className={cx("@container grid min-w-0 gap-3 rounded-2xl border p-4", TONE_CARD[line.tone])} aria-label={`Delivery: ${title}`} data-delivery-state={line.tone}>
      <div className="flex items-start gap-2.5">
        <ToneIcon tone={line.tone} />
        <div className="min-w-0 flex-1 pt-0.5">
          <h3 className="flex flex-wrap items-baseline gap-x-2 text-[15px] font-medium tracking-[-0.01em]">
            {title}
            {since &&
              (d.checks_url ? (
                <a href={d.checks_url} target="_blank" rel="noreferrer" title="The CI checks on GitHub" className="inline-flex items-center gap-1 text-[13px] font-normal text-fg-2 hover:text-fg hover:underline">
                  · {since} <ExternalLink className="size-3 shrink-0" />
                </a>
              ) : (
                <span className="text-[13px] font-normal text-fg-2">· {since}</span>
              ))}
          </h3>
          {reason && (
            <div className={cx("mt-px text-[12.5px]", line.tone === "stalled" ? "text-bad" : line.tone === "needs_you" ? "text-warn" : "text-fg-2")}>
              {line.href ? <a href={line.href} target="_blank" rel="noreferrer" className="underline">{reason}</a> : reason}
            </div>
          )}
        </div>
        <DeliveryButtons d={d} a={a} />
      </div>
      <SaidLine said={a.said} />
      <ErrorLine error={a.error} />
      {children}
      {d.behind && <div className="text-[12.5px] text-warn" data-delivery-behind>{d.behind.count} behind {d.behind.base}: the Dev merges it in before submitting.</div>}
      {d.draft_again && <div className={`text-[12.5px] ${d.draft_again.ok ? "text-fg-3" : "text-warn"}`} data-delivery-draft-again>{d.draft_again.text}</div>}
      {d.no_ci?.map((l) => <div key={l} className="text-[12.5px] text-warn" data-delivery-no-ci>{l}</div>)}
      {d.workflows && <WorkflowLine check={d.workflows} />}
    </section>
  );
}

/** The last action's answer: its first sentence with a green check, the rest (a workflow run id…) behind More. */
function SaidLine({ said }: { said: string | null }) {
  const [open, setOpen] = useState(false);
  const id = useId();
  if (!said) return null;
  const { head, rest } = firstSentence(said);
  return (
    <div role="status" className="flex flex-wrap items-baseline gap-1.5 text-[12.5px] text-fg-2">
      <Check className="size-3 shrink-0 self-center text-good" />
      <span>{head}</span>
      {rest && <Toggle open={open} onToggle={() => setOpen(!open)} controls={id}>More</Toggle>}
      {rest && <span id={id} hidden={!open} className="basis-full pl-[18px] text-[12px] text-fg-3 [overflow-wrap:anywhere]">{rest}</span>}
    </div>
  );
}

/** An agent's sticker and name, linked to the agent. */
function AgentLink({ id, name, agentById }: { id: string; name: string; agentById?: Map<string, Agent> }) {
  const a = agentById?.get(id);
  return (
    <Link to={`/agents/${id}`} className="inline-flex min-w-0 items-center gap-1.5 text-[12.5px] whitespace-nowrap text-accent hover:underline">
      {a && <Sticker avatar={a.avatar} lead={a.role === "lead"} shared={!!a.shared_by} size={18} />}
      <span className="truncate">{name}</span>
    </Link>
  );
}

const SEGMENT: Record<Segment, string> = { done: "bg-good", active: "bg-accent", ci: "bg-accent/45", you: "bg-warn", todo: "bg-ink-600" };
const CHIP: Record<string, string> = { good: "bg-good/15 text-good", accent: "bg-accent/15 text-accent", warn: "bg-warn/15 text-warn", muted: "bg-fg-3/15 text-fg-3", ci: "bg-info/15 text-info" };

/** A spec Delivery's progress: a segment per ticket, "N of M done", the spec PR and the Actions minutes, then a row
 *  per ticket in play with its state and who has it. */
function SpecProgress({ d, repo, agentById }: { d: IssueDelivery; repo?: string; agentById?: Map<string, Agent> }) {
  const tickets = d.tickets ?? [];
  const segments = barSegments(d);
  const done = segments.filter((x) => x === "done").length;
  const elsewhere = tickets.filter((x) => x.state === "elsewhere");
  const minutes = actionsMinutes(d);
  // Paused or stalled, the tickets in play don't move.
  const still = ["paused", "stalled"].includes(d.state_line?.tone ?? d.state);
  const rows = ticketRows(d);
  return (
    <>
      <div className="grid gap-1.5">
        {segments.length > 0 && (
          <div className="flex h-1.5 gap-[3px]" role="img" aria-label={`${done} of ${segments.length} tickets done`}>
            {segments.map((x, i) => <i key={i} className={cx("flex-1 rounded-full", still && x === "active" ? "bg-fg-3" : SEGMENT[x])} />)}
          </div>
        )}
        <div className="flex flex-wrap justify-between gap-x-3 gap-y-0.5 text-[12.5px] text-fg-2">
          <span>
            <b className="font-medium text-fg">{done} of {tickets.length}</b> tickets done
            {elsewhere.length > 0 && <span className="text-fg-3"> · {elsewhere.length} built elsewhere</span>}
          </span>
          <span className="inline-flex flex-wrap gap-x-1.5 text-fg-3">
            {d.pr && <PrLink repo={repo} pr={d.pr}>Spec PR #{d.pr}</PrLink>}
            {d.pr && minutes && <span>·</span>}
            {minutes && <span title={minutes.title} data-delivery-minutes>{minutes.text}</span>}
          </span>
        </div>
      </div>
      {elsewhere.map((x) => <div key={x.number} className="-mt-1.5 text-[12px] text-fg-3">#{x.number} {x.skipped}: it counts as done when it closes.</div>)}
      {rows.length > 0 && (
        <ul className="grid border-t border-line">
          {rows.map(({ ticket: x, who, lead }) => {
            const st = ticketState({ ...x, waiting_for_lead: lead });
            return (
              <li key={x.number} className="grid grid-cols-[50px_minmax(0,1fr)_auto] items-center gap-x-2.5 gap-y-1 border-b border-line py-[7px] text-[13px] last:border-b-0 @min-[440px]:grid-cols-[50px_minmax(0,1fr)_auto_128px]">
                <span className="font-mono text-[12px] text-fg-3">#{x.number}</span>
                <span className="col-span-2 truncate @min-[440px]:col-span-1">{x.title}</span>
                <span className={cx("col-start-2 justify-self-start rounded-full px-2 py-px text-[11.5px] whitespace-nowrap @min-[440px]:col-start-auto", CHIP[still && st.tone === "accent" ? "muted" : x.waiting_for_ci ? "ci" : st.tone])}>{st.text}</span>
                <span className="col-span-2 col-start-2 flex min-w-0 items-center justify-self-start @min-[300px]:col-span-1 @min-[300px]:col-start-auto @min-[300px]:justify-self-end @min-[440px]:justify-self-start">
                  {who?.kind === "agent" && <AgentLink id={who.id} name={who.name} agentById={agentById} />}
                  {who?.kind === "ci" && (d.checks_url ? <a href={d.checks_url} target="_blank" rel="noreferrer" className="inline-flex items-center gap-1 text-[12.5px] whitespace-nowrap text-fg-3 hover:text-fg hover:underline">GitHub checks <ExternalLink className="size-3" /></a> : <span className="text-[12.5px] text-fg-3">GitHub checks</span>)}
                  {who?.kind === "you" && <span className="text-[12.5px] text-warn">You</span>}
                  {who?.kind === "lead" && <span className="text-[12.5px] text-fg-3">The Lead</span>}
                </span>
                {x.waiting && <span className="col-[2/-1] -mt-[3px] text-[12px] text-fg-3">{x.waiting}</span>}
              </li>
            );
          })}
        </ul>
      )}
    </>
  );
}

/** A PR on GitHub, or its number in a plan kept in Loft. */
function PrLink({ repo, pr, children }: { repo?: string; pr: number; children: ReactNode }) {
  return repo ? (
    <a href={`https://github.com/${repo}/pull/${pr}`} target="_blank" rel="noreferrer" className="inline-flex items-center gap-1 hover:text-fg hover:underline">
      {children} <ExternalLink className="size-3 shrink-0" />
    </a>
  ) : (
    <span>{children}</span>
  );
}

/** Pause and Resume on a Delivery's card. Pause stops the run working on a running Delivery and sends no more
 *  wakes. Resume, on a stalled or paused Delivery or one whose ticket or final review waits for the user after too
 *  many changes rounds, checks what was done meanwhile, then wakes only the agent its step waits on (the Dev, with
 *  a fresh set of rounds, for one waiting for the user). The card shows what it did, or why it refused. */
function useDeliveryActions(t: Task, setD: (d: IssueDelivery) => void) {
  const pause = useAction();
  const resume = useAction();
  const reopen = useAction();
  const [said, setSaid] = useState<string | null>(null);
  const all = [pause, resume, reopen];
  const run = (a: ReturnType<typeof useAction>, call: typeof api.pauseIssueDelivery) => {
    setSaid(null);
    // One line under the buttons: the last action's.
    for (const x of all) x.setError(null);
    a.run(async () => {
      const r = await call(t.id);
      setD(r);
      setSaid(r.message);
    });
  };
  return {
    pause: () => run(pause, api.pauseIssueDelivery),
    resume: () => run(resume, api.resumeIssueDelivery),
    reopen: () => run(reopen, api.reopenIssueDelivery),
    pending: { pause: pause.busy, resume: resume.busy, reopen: reopen.busy },
    busy: all.some((x) => x.busy),
    said,
    error: pause.error ?? resume.error ?? reopen.error,
  };
}

function DeliveryButtons({ d, a }: { d: IssueDelivery | null; a: ReturnType<typeof useDeliveryActions> }) {
  const show = deliveryButtons(d);
  return (
    <>
      {show.pause && (
        <ActionButton variant="ghost" icon={<Pause className="size-3.5" />} pending={a.pending.pause} pendingLabel="Pausing…" disabled={a.busy} onClick={a.pause}>
          Pause
        </ActionButton>
      )}
      {show.resume && (
        <ActionButton icon={<Play className="size-3.5" />} pending={a.pending.resume} pendingLabel="Resuming…" disabled={a.busy} onClick={a.resume}>
          Resume
        </ActionButton>
      )}
      {show.reopen && (
        <ActionButton icon={<RotateCcw className="size-3.5" />} pending={a.pending.reopen} pendingLabel="Reopening…" disabled={a.busy} onClick={a.reopen} title="Build the tickets published since; the spec PR goes back to draft">
          Reopen delivery
        </ActionButton>
      )}
    </>
  );
}


/** On a standalone ticket: Start delivery, which makes its branch (and on GitHub its draft PR) and hands it to the
 *  team's Dev. Once started, the card says where it stands, who has it, its PR and the Actions minutes. */
export function DeliveryCard({ task: t, agentById }: { task: Task; agentById?: Map<string, Agent> }) {
  const start = useAction();
  // Started before (here, on another device or from the end-of-planning card): say who has it.
  const [d, setD] = useIssueDelivery(t);
  const r = useDeliveryActions(t, setD);
  const n = t.github?.number;
  if (d?.started) {
    const minutes = actionsMinutes(d);
    const parts = [
      !d.agent_id && <span key="gone">The agent building it is gone</span>,
      d.agent_id && <span key="who" className="inline-flex items-center gap-1.5">with <AgentLink id={d.agent_id} name={d.agent_name ?? "An agent"} agentById={agentById} /></span>,
      d.pr && <PrLink key="pr" repo={t.github?.repo} pr={d.pr}>PR #{d.pr}</PrLink>,
      minutes && <span key="min" title={minutes.title} data-delivery-minutes>{minutes.text}</span>,
    ].filter(Boolean);
    return (
      <StartedCard d={d} a={r}>
        {parts.length > 0 && (
          <div className="flex flex-wrap items-center gap-x-1.5 text-[12.5px] text-fg-3">
            {parts.flatMap((x, i) => (i ? [<span key={`dot${i}`}>·</span>, x] : [x]))}
          </div>
        )}
        {!n && <div className="text-[12.5px] text-fg-3">Done when you merge it from Loft.</div>}
      </StartedCard>
    );
  }
  return (
    <section className="rounded-2xl border border-accent/25 bg-accent/[0.05] p-4">
      <div className="flex flex-wrap items-center gap-3">
        <div className="min-w-0 flex-1">
          <div className="text-[14px]">Start delivery</div>
          <div className="mt-0.5 text-[12.5px] text-fg-3">
            {!n
              ? d?.cannot_start ?? `Loft makes a ticket branch in ${t.project}'s own repo, then has the team's Dev build it and QA, Security and Code Review check it. You merge it from Loft: nothing goes to GitHub.`
              : `Loft opens a ticket/${n} branch and a draft PR that closes #${n}, then has the team's Dev build it and QA, Security and Code Review check it.`}
          </div>
        </div>
        {!d?.cannot_start && (
          <ActionButton icon={<Play className="size-3.5" />} pending={start.busy} pendingLabel={startDeliveryLabel(true)} onClick={() => start.run(async () => setD(await api.startIssueDelivery(t.id)))}>
            {startDeliveryLabel(false)}
          </ActionButton>
        )}
      </div>
      <ErrorLine error={start.error} className="mt-2" />
    </section>
  );
}

/** On an open spec on GitHub: Start delivery builds its Delivery from the spec's sub-issues. Once started, the card
 *  says where it stands, how many tickets are done, and who has each ticket in play. */
export function SpecDeliveryCard({ task: t, agentById }: { task: Task; agentById?: Map<string, Agent> }) {
  const starting = useAction();
  const [warn, setWarn] = useState(false);
  // Started before (here, on another device or from the end-of-planning card): say who has it.
  const [d, setD, reload] = useIssueDelivery(t);
  const r = useDeliveryActions(t, setD);
  const start = () => {
    setWarn(false);
    starting.run(async () => {
      try {
        setD(await api.startIssueDelivery(t.id));
      } catch (e) {
        reload();
        throw e;
      }
    });
  };
  if (d?.started)
    return (
      <StartedCard d={d} a={r} rowsWait>
        <SpecProgress d={d} repo={t.github?.repo} agentById={agentById} />
      </StartedCard>
    );
  return (
    <section className="rounded-2xl border border-accent/25 bg-accent/[0.05] p-4">
      <div className="flex flex-wrap items-center gap-3">
        <div className="min-w-0 flex-1">
          <div className="text-[14px]">Start delivery</div>
          <div className="mt-0.5 text-[12.5px] text-fg-3">
            Loft builds the open sub-issues of #{t.github?.number} one at a time on its spec branch and draft spec PR, starting with the first unblocked one on the team's Dev.
          </div>
        </div>
        <ActionButton icon={<Play className="size-3.5" />} pending={starting.busy} pendingLabel={startDeliveryLabel(true)} onClick={d?.waits_on?.length ? () => setWarn(true) : start}>
          {startDeliveryLabel(false)}
        </ActionButton>
      </div>
      {warn && !!d?.waits_on?.length && <StartWarning waits={d.waits_on} onStart={start} startPending={starting.busy} onCancel={() => setWarn(false)} onStarted={reload} />}
      {d?.workflows && <div className="mt-3"><WorkflowLine check={d.workflows} /></div>}
      <ErrorLine error={starting.error} className="mt-2" />
    </section>
  );
}

/** On an open Loft-only issue: what Publish to GitHub would create, and the button, or why it can't yet. */
export function PublishCard({ task: t, repo, onEdit }: { task: Task; repo?: string; onEdit: () => void }) {
  const why = publishBlocked(t, repo);
  const publish = useAction();
  return (
    <section className="rounded-2xl border border-line-strong bg-ink-850 p-4">
      <div className="flex flex-wrap items-start gap-3">
        <CloudUpload className="mt-0.5 size-4 shrink-0 text-fg-2" />
        <div className="min-w-0 flex-1 space-y-1">
          <div className="text-[14px]">Publish as a GitHub issue</div>
          {why ? (
            <div className="text-[12.5px] text-fg-3">
              {t.project ? `${why}.` : "It needs a project with a GitHub repo."}{" "}
              <button className="text-accent underline decoration-accent/30 underline-offset-2" onClick={onEdit}>
                {t.project ? "Change the project" : "Pick a project"}
              </button>
            </div>
          ) : (
            <>
              <div className="font-mono text-[11.5px] text-fg-2">
                {repo} · {t.labels.length ? t.labels.join(", ") : "no labels"} · {t.owner ? `owner ${t.owner}` : "no owner"}
              </div>
              <div className="text-[12.5px] text-fg-3">The issue stays in Loft and links to it. From then on its title, description and labels are edited on GitHub too; the agent, progress and thread stay in Loft.</div>
            </>
          )}
        </div>
        <ActionButton variant="secondary" icon={<CloudUpload className="size-3.5" />} pending={publish.busy} pendingLabel="Publishing…" disabled={!!why} onClick={() => publish.run(() => api.publishTask(t.id))} title={why ?? `Create it on ${repo}`}>
          Publish to GitHub
        </ActionButton>
      </div>
      <ErrorLine error={publish.error} className="mt-2" />
    </section>
  );
}

/** Buttons on a task's page: run, reassign, done, reopen, cancel, edit, copy link, delete. */
export function TaskActions({ task: t, agents, projects = [], edit = 0 }: { task: Task; agents: Agent[]; projects?: string[]; edit?: number }) {
  const navigate = useNavigate();
  const [dialog, setDialog] = useState<"run" | "cancel" | "delete" | "edit" | null>(null);
  // The Publish card's "Pick a project" opens Edit here.
  useEffect(() => {
    if (edit) setDialog("edit");
  }, [edit]);
  const runNow = useAction();
  const markDone = useAction();
  const reopen = useAction();
  const stop = useAction();
  const cancel = useAction();
  const remove = useAction();
  const all = [runNow, markDone, reopen, stop, cancel, remove];
  const busy = all.some((a) => a.busy);
  const [copyError, setCopyError] = useState<string | null>(null);
  const error = copyError ?? all.map((a) => a.error).find(Boolean) ?? null;
  const [copied, setCopied] = useState(false);
  const active = ACTIVE.includes(t.status);
  const spec = isSpec(t);
  const finished = FINISHED.includes(t.status);
  const stuck = STUCK.includes(t.status);
  const agent = agents.find((a) => a.id === t.agent_id);

  // One error line for them all: the last action's.
  const act = (a: ReturnType<typeof useAction>, f: () => Promise<unknown>) => {
    for (const x of all) x.setError(null);
    setCopyError(null);
    a.run(async () => {
      await f();
      setDialog(null);
    });
  };

  const copyLink = async () => {
    try {
      await navigator.clipboard.writeText(`${window.location.origin}/issues/${t.id}`);
      setCopied(true);
      setTimeout(() => setCopied(false), 1500);
    } catch {
      setCopyError("Couldn't copy the link.");
    }
  };

  return (
    <div className="space-y-2">
      <div className="flex flex-wrap gap-2">
        {/* A spec is split into tickets; each ticket goes to an agent, never the spec as one task. */}
        {spec && <span className="font-mono text-[11px] text-fg-3">A spec: its tickets go to agents.</span>}
        {!spec && !active && !finished && agent && (
          <ActionButton icon={<Play className="size-3 fill-current" />} pending={runNow.busy} pendingLabel="Starting…" disabled={busy} onClick={() => act(runNow, () => api.runTask(t.id))}>
            Run with {agent.name}
          </ActionButton>
        )}
        {/* Blocked or failed: the card with the reason has Send to…. */}
        {!spec && !active && !stuck && (
          <button className="btn" disabled={busy} onClick={() => setDialog("run")}>
            <UserRoundPlus className="size-3.5" /> {agent ? (finished ? "Run again with…" : "Run with another agent…") : "Run with an agent…"}
          </button>
        )}
        {!active && t.status !== "done" && t.status !== "cancelled" && (
          <ActionButton variant="secondary" icon={<Check className="size-3.5" />} pending={markDone.busy} pendingLabel="Marking done…" disabled={busy} onClick={() => act(markDone, () => api.updateTask(t.id, { status: "done" }))}>
            Mark done
          </ActionButton>
        )}
        {finished && (
          <ActionButton variant="secondary" icon={<RotateCcw className="size-3.5" />} pending={reopen.busy} pendingLabel="Reopening…" disabled={busy} onClick={() => act(reopen, () => api.updateTask(t.id, { status: "inbox" }))}>
            Reopen
          </ActionButton>
        )}
        {!finished && (
          <button className="btn" disabled={busy} onClick={() => setDialog("cancel")}>
            <X className="size-3.5" /> Cancel issue
          </button>
        )}
        <button className="btn-ghost" onClick={() => setDialog("edit")} title="Edit title, description, labels and owner">
          <Pencil className="size-3.5" /> Edit
        </button>
        <button className="btn-ghost" onClick={copyLink} title="Copy a link to this issue">
          <Link2 className="size-3.5" /> {copied ? "Copied" : "Copy link"}
        </button>
        {!active && (
          <button className="btn-ghost text-fg-3 hover:text-bad" onClick={() => setDialog("delete")} title="Delete this issue">
            <Trash2 className="size-3.5" />
          </button>
        )}
      </div>
      {/* While Cancel or Delete asks, its error shows in the dialog only. */}
      <ErrorLine error={dialog === "cancel" || dialog === "delete" ? null : error} />

      {dialog === "run" && <RunDialog task={t} agents={agents} onClose={() => setDialog(null)} />}
      {dialog === "edit" && <EditDialog task={t} projects={projects} onClose={() => setDialog(null)} />}
      {dialog === "cancel" && (
        <Dialog title="Cancel this issue?" onClose={() => setDialog(null)} className="space-y-4 p-5">
          <h3 className="text-[15px] font-medium">Cancel this issue?</h3>
          <p className="text-[13px] text-fg-2">
            It's marked cancelled.{" "}
            {active && agent ? `${agent.name} is told to stop working on it; you can also stop its current run, which may be doing other work too.` : "Nobody is working on it right now."}
          </p>
          <div className="flex flex-wrap justify-end gap-2">
            <button className="btn-ghost" onClick={() => setDialog(null)}>Keep it</button>
            {active && agent?.running && (
              <ActionButton variant="secondary" pending={stop.busy} pendingLabel="Stopping…" disabled={busy} onClick={() => act(stop, () => api.cancelTask(t.id, true))}>Cancel and stop {agent.name}</ActionButton>
            )}
            <ActionButton variant="danger" pending={cancel.busy} pendingLabel="Cancelling…" disabled={busy} onClick={() => act(cancel, () => api.cancelTask(t.id, false))}>Cancel issue</ActionButton>
          </div>
          <ErrorLine error={error} />
        </Dialog>
      )}
      {dialog === "delete" && (
        <ConfirmDialog
          title="Delete this issue?"
          body="It's removed with its thread. Sub-issues stay, without a parent. This can't be undone."
          cancelLabel="Keep it"
          confirmLabel="Delete"
          pendingLabel="Deleting…"
          danger
          pending={busy}
          error={error}
          onConfirm={() => act(remove, async () => { await api.deleteTask(t.id); navigate({ pathname: "/issues", search: window.location.search }); })}
          onClose={() => setDialog(null)}
        />
      )}
    </div>
  );
}

function RunDialog({ task: t, agents, onClose }: { task: Task; agents: Agent[]; onClose: () => void }) {
  const ordered = issuePickerOrder(agents, t.project);
  // The agent already on it stays picked; otherwise the first in the order.
  const [agentId, setAgentId] = useState(t.agent_id || ordered[0]?.id || "");
  const [note, setNote] = useState("");
  const send = useAction();
  const run = () =>
    send.run(async () => {
      // A done or cancelled task goes back to ready first: the server only runs open tasks. A blocked or failed
      // one goes as it is, so the agent gets why it stopped.
      if (t.status === "done" || t.status === "cancelled") await api.updateTask(t.id, { status: "ready" });
      await api.runTask(t.id, agentId, note);
      onClose();
    });
  const again = STUCK.includes(t.status);
  const title = again ? `Send “${t.title}” to…` : `Run “${t.title}”`;
  return (
    <Dialog title={title} onClose={onClose} className="space-y-4 p-5">
      <h3 className="text-[15px] font-medium">{title}</h3>
      <AgentSelect agents={ordered} value={agentId} onChange={setAgentId} placeholder="Pick an agent" />
      <textarea
        value={note}
        onChange={(e) => setNote(e.target.value)}
        rows={3}
        placeholder={again ? "What changed, or how to get past it (optional)" : "Anything to add for the agent (optional)"}
        className="w-full resize-none rounded-xl border border-line-strong bg-ink-850 px-3 py-2 text-[13px] outline-none placeholder:text-fg-3"
      />
      {again && <p className="text-[12px] text-fg-3">It goes back to in progress. The agent gets the description and why it was {t.status}.</p>}
      <div className="flex justify-end gap-2">
        <button className="btn-ghost" onClick={onClose}>Cancel</button>
        <ActionButton
          icon={again ? <UserRoundPlus className="size-3.5" /> : <Play className="size-3 fill-current" />}
          pending={send.busy}
          pendingLabel={again ? "Sending…" : "Starting…"}
          disabled={!agentId}
          onClick={run}
        >
          {again ? "Send" : "Run"}
        </ActionButton>
      </div>
      <ErrorLine error={send.error} />
    </Dialog>
  );
}

/** A blocked or failed issue: why it stopped, up front, and Send to… to hand it to an agent again (another one, or
 *  the same one once the block is cleared). */
export function StuckCard({ task: t, agents }: { task: Task; agents: Agent[] }) {
  const [sending, setSending] = useState(false);
  const agent = agents.find((a) => a.id === t.agent_id);
  const failed = t.status === "failed";
  return (
    <section className={cx("rounded-2xl border p-4", failed ? "border-bad/30 bg-bad/[0.06]" : "border-warn/30 bg-warn/[0.06]")}>
      <div className="flex flex-wrap items-start gap-3">
        <div className="min-w-0 flex-1">
          <div className="text-[14px] text-fg">{failed ? "Failed" : "Blocked"}{agent ? ` · ${agent.name}` : ""}</div>
          <div className="mt-1 whitespace-pre-wrap break-words text-[13px] text-fg-2">{t.error.trim() || "No reason given."}</div>
        </div>
        {!isSpec(t) && (
          <button className="btn-primary" onClick={() => setSending(true)} title="Hand it to an agent again, with this reason">
            <UserRoundPlus className="size-3.5" /> Send to…
          </button>
        )}
      </div>
      {sending && <RunDialog task={t} agents={agents} onClose={() => setSending(false)} />}
    </section>
  );
}

/** Closed on GitHub while an agent works on it: the work wasn't stopped; the user decides. */
export function ClosedOnGithubCard({ task: t }: { task: Task }) {
  const cancel = useAction();
  const keep = useAction();
  const busy = cancel.busy || keep.busy;
  // One error line for both: the last action's.
  const act = (a: ReturnType<typeof useAction>, f: () => Promise<unknown>) => {
    cancel.setError(null);
    keep.setError(null);
    a.run(f);
  };
  const n = t.github?.number;
  return (
    <section className="rounded-2xl border border-warn/30 bg-warn/[0.06] p-4">
      <div className="flex flex-wrap items-center gap-3">
        <div className="min-w-0 flex-1">
          <div className="text-[14px] text-fg">#{n} was closed on GitHub</div>
          <div className="mt-0.5 text-[12.5px] text-fg-2">It's still being worked on here. Cancel it, or keep working and reopen #{n} on GitHub.</div>
        </div>
        <ActionButton variant="secondary" icon={<X className="size-3.5" />} pending={cancel.busy} pendingLabel="Cancelling…" disabled={busy} onClick={() => act(cancel, () => api.cancelTask(t.id, false))}>
          Cancel issue
        </ActionButton>
        <ActionButton icon={<RotateCcw className="size-3.5" />} pending={keep.busy} pendingLabel="Saving…" disabled={busy} onClick={() => act(keep, () => api.keepWorking(t.id))}>
          Keep working
        </ActionButton>
      </div>
      <ErrorLine error={cancel.error ?? keep.error} className="mt-2" />
    </section>
  );
}

/** The comment box under a task's thread. */
export function CommentBox({ task: t, agent: onIt, agents }: { task: Task; agent?: Agent; agents: Agent[] }) {
  const [text, setText] = useState("");
  // Nobody on the issue: pick who gets it, as a hand-off does, or keep it as a note.
  const [picked, setPicked] = useState("");
  const agent = onIt ?? agents.find((a) => a.id === picked);
  const box = useRef<HTMLTextAreaElement>(null);
  useAutoGrow(box, text, 2);
  const [send, setSend] = useState(true);
  const [github, setGithub] = useState(true);
  const [reopen, setReopen] = useState(false);
  const comment = useAction();
  const [note, setNote] = useState<string | null>(null);
  const finished = FINISHED.includes(t.status);
  // A failed issue always runs again with what you send; done or cancelled ones only when you ask.
  const rerun = t.status === "failed" || (finished && reopen);
  // "@" in the box (comment or note) offers agents to mention; Escape closes it until the text changes.
  const [menuIndex, setMenuIndex] = useState(0);
  const [closedAt, setClosedAt] = useState<string | null>(null);
  const query = atQuery(text);
  const groups = query === undefined || closedAt === text ? [] : mentionGroups(agents, t.project, query);
  const flat = groups.flatMap((g) => g.agents);
  const marks: Record<string, string> = { ...(t.created_by ? { [t.created_by]: "created it" } : {}), ...(t.agent_id ? { [t.agent_id]: "on this issue" } : {}) };
  const told = mentionedIn(text, agents);
  const pick = (a: Agent) => {
    setText((v) => insertMention(v, a));
    box.current?.focus();
  };
  useEffect(() => setMenuIndex(0), [query]);

  useEffect(() => {
    setText("");
    setReopen(false);
    setPicked("");
    comment.setError(null);
  }, [t.id, comment.setError]);
  useEffect(() => {
    if (!note) return;
    const id = setTimeout(() => setNote(null), 4000);
    return () => clearTimeout(id);
  }, [note]);

  const post = async () => {
    const v = text.trim();
    if (!v) return;
    await comment.run(async () => {
      const sending = !!agent && send;
      const posting = !!t.github && github;
      const r = await api.commentTask(t.id, v, { send: sending, github: posting, reopen: sending && rerun, agent_id: onIt ? undefined : agent?.id });
      setText("");
      setReopen(false);
      setPicked("");
      setNote(
        r.task ? `Reopened; ${agent!.name} is on it${r.queued ? " after its current run" : ""}.`
        : r.delivered_to ? `Sent to ${agent!.name}${r.queued ? "; it reads it after its current run" : ""}.`
        : posting ? "Saved; it goes to GitHub once approved."
        : "Saved as a private note.",
      );
    });
  };

  const label = !agent || !send ? (t.github && github ? "Comment" : "Add note") : rerun ? "Reopen and send" : `Send to ${agent.name}`;
  return (
    <div className="space-y-2">
      {flat.length > 0 && <MentionMenu groups={groups} index={Math.min(menuIndex, flat.length - 1)} marks={marks} onHover={setMenuIndex} onPick={pick} />}
      <div className="rounded-2xl border border-line-strong bg-ink-850 p-2 pl-3 transition focus-within:border-accent/40">
        <textarea
          value={text}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={(e) => {
            if (flat.length > 0) {
              if (e.key === "ArrowDown" || e.key === "ArrowUp") {
                e.preventDefault();
                setMenuIndex((i) => (i + (e.key === "ArrowDown" ? 1 : flat.length - 1)) % flat.length);
                return;
              }
              if ((e.key === "Enter" || e.key === "Tab") && !e.shiftKey && !e.metaKey && !e.ctrlKey && !e.nativeEvent.isComposing) {
                e.preventDefault();
                pick(flat[Math.min(menuIndex, flat.length - 1)]);
                return;
              }
              if (e.key === "Escape") {
                e.preventDefault();
                setClosedAt(text);
                return;
              }
            }
            if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
              e.preventDefault();
              post();
            }
          }}
          ref={box}
          rows={2}
          placeholder={agent && send ? `Comment, or ask ${agent.name} about this issue… (@ to mention an agent)` : "A note on this issue… (@ to mention an agent)"}
          className="w-full resize-none bg-transparent py-1 text-[13.5px] outline-none placeholder:text-fg-3"
        />
        <div className="flex flex-wrap items-center gap-3">
          {!onIt && (
            <select value={picked} onChange={(e) => setPicked(e.target.value)} className="chip bg-ink-850 text-[11px]" aria-label="Agent to send it to">
              <option value="">Nobody: keep it as a note</option>
              {issuePickerOrder(agents, t.project).map((a) => <option key={a.id} value={a.id}>Send to {a.name}</option>)}
            </select>
          )}
          {onIt && (
            <label className="flex items-center gap-1.5 font-mono text-[11px] text-fg-2">
              <input type="checkbox" checked={send} onChange={(e) => setSend(e.target.checked)} className="accent-[var(--color-accent)]" />
              Send to {onIt.name}
            </label>
          )}
          {agent && send && finished && t.status !== "failed" && (
            <label className="flex items-center gap-1.5 font-mono text-[11px] text-fg-2" title="Run it again with this comment as the instruction">
              <input type="checkbox" checked={reopen} onChange={(e) => setReopen(e.target.checked)} className="accent-[var(--color-accent)]" />
              Reopen and run again
            </label>
          )}
          {t.github && (
            <label className="flex items-center gap-1.5 font-mono text-[11px] text-fg-2" title="After approval, per the comment setting in Settings">
              <input type="checkbox" checked={github} onChange={(e) => setGithub(e.target.checked)} className="accent-[var(--color-accent)]" />
              Post on GitHub
            </label>
          )}
          {(!agent || !send) && !(t.github && github) && (
            <span className="font-mono text-[11px] text-fg-3">
              {told.length > 0 ? `Private: only ${told.map((a) => `@${a.name}`).join(", ")} ${told.length > 1 ? "are" : "is"} told.` : "Private: no agent is told."}
            </span>
          )}
          <ActionButton
            variant={agent && send ? "primary" : "secondary"}
            className="ml-auto"
            icon={<ArrowUp className="size-3.5" />}
            pending={comment.busy}
            pendingLabel={agent && send ? "Sending…" : "Saving…"}
            disabled={!text.trim()}
            onClick={post}
          >
            {label}
          </ActionButton>
        </div>
      </div>
      <div className="flex justify-between font-mono text-[10.5px] text-fg-3">
        <span>⌘↵ to send</span>
        <ResultLine said={note ? { ok: true, text: note } : null} />
      </div>
      <ErrorLine error={comment.error} />
    </div>
  );
}

/** "New Loft issue" from the list. */
export function NewTaskDialog({ agents, projects, onClose }: { agents: Agent[]; projects: string[]; onClose: () => void }) {
  const navigate = useNavigate();
  const [title, setTitle] = useState("");
  const [description, setDescription] = useState("");
  const [labels, setLabels] = useState("");
  const [owner, setOwner] = useState("");
  const [agentId, setAgentId] = useState("");
  const [priority, setPriority] = useState<Task["priority"]>("normal");
  const [project, setProject] = useState("");
  const [start, setStart] = useState(true);
  const agent = agents.find((a) => a.id === agentId);
  const choices = projectChoices(agent, [...projects, ...agents.flatMap(projectsOf)]);
  const warning = outsideWarning(agent, project);
  // Picking an agent moves the project to its main one, unless one was typed that isn't the last agent's.
  const pickAgent = (id: string) => {
    const next = agents.find((a) => a.id === id);
    if (!project.trim() || (agent && projectsOf(agent).includes(project.trim()))) setProject(next ? (projectsOf(next)[0] ?? "") : "");
    setAgentId(id);
  };
  const creating = useAction();
  const create = () =>
    creating.run(async () => {
      const t = await api.createTask({ title: title.trim(), description, labels: parseLabels(labels), owner: owner.trim(), agent_id: agentId || null, priority, project });
      if (agentId && start) await api.runTask(t.id);
      onClose();
      navigate({ pathname: `/issues/${t.id}`, search: window.location.search });
    });
  const field = FIELD;
  return (
    <Dialog title="New Loft issue" onClose={onClose} className="space-y-4 p-5">
      <h3 className="text-[15px] font-medium">New Loft issue</h3>
      <input autoFocus value={title} onChange={(e) => setTitle(e.target.value)} placeholder="What needs doing" className={field} />
      <IssueFields {...{ description, setDescription, labels, setLabels, owner, setOwner }} />
      <AgentSelect agents={issuePickerOrder(agents, project)} value={agentId} onChange={pickAgent} placeholder="No agent (a to-do for you)" />
      <div className="flex gap-2">
        <select value={priority} onChange={(e) => setPriority(e.target.value as Task["priority"])} className={field} aria-label="Priority">
          {["low", "normal", "high", "urgent"].map((p) => <option key={p} value={p}>{p} priority</option>)}
        </select>
        <input list="task-projects" value={project} onChange={(e) => setProject(e.target.value)} placeholder="Project" className={field} aria-label="Project" />
        <datalist id="task-projects">{[...choices.mine, ...choices.others].map((p) => <option key={p} value={p} />)}</datalist>
      </div>
      {agent && choices.mine.length + choices.others.length > 0 && (
        <div className="flex flex-wrap items-center gap-1.5" aria-label="Projects">
          {[...choices.mine, ...choices.others].map((p) => (
            <button
              key={p}
              type="button"
              onClick={() => setProject(p)}
              title={choices.mine.includes(p) ? `${agent.name} works in ${p}` : `${agent.name} doesn't work in ${p}`}
              className={cx(
                "rounded-full border px-2 py-0.5 font-mono text-[11px] transition",
                project.trim() === p ? "border-accent/60 bg-accent/10 text-accent" : choices.mine.includes(p) ? "border-line-strong text-fg-2 hover:text-fg" : "border-line text-fg-3 opacity-60 hover:opacity-100",
              )}
            >
              {p}
            </button>
          ))}
        </div>
      )}
      {warning && <Callout tone="warn" icon={<TriangleAlert />}>{warning}</Callout>}
      {agentId && (
        <label className="flex items-center gap-1.5 font-mono text-[11px] text-fg-2">
          <input type="checkbox" checked={start} onChange={(e) => setStart(e.target.checked)} className="accent-[var(--color-accent)]" />
          Start now
        </label>
      )}
      <div className="flex justify-end gap-2">
        <button className="btn-ghost" onClick={onClose}>Cancel</button>
        <ActionButton pending={creating.busy} pendingLabel="Creating…" disabled={!title.trim()} onClick={create}>Create</ActionButton>
      </div>
      <ErrorLine error={creating.error} />
    </Dialog>
  );
}
