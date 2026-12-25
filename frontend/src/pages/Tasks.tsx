import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { Link, useLocation, useNavigate, type To, useParams, useSearchParams } from "react-router";
import Markdown from "react-markdown";
import remarkGfm from "remark-gfm";
import { ArrowLeft, ChevronRight, CircleCheck, CircleDot, ExternalLink, ListFilter, MessageSquare, NotebookPen, Plus, RefreshCw, Search, X } from "lucide-react";
import { api, type MirrorSync, type Agent, type Task, type TaskComment } from "../lib/api";
import { parseFilters, resolveFrom, withFilters, type IssueFilters, type Source } from "../lib/issueFilters";
import { useServerEvents, type ServerEvent } from "../lib/events";
import { tasksList, useAgents, useRepos, useTasks } from "../hooks/lists";
import { linkMentions, MENTION_TITLE } from "../lib/mentionPicker";
import { cx } from "../lib/format";
import { fmtDate, fmtDateTime, relTime } from "../lib/time";
import { Sticker } from "../components/Sticker";
import { GithubUser } from "../components/GithubUser";
import { createdByMe, filterIssues, SOURCES } from "../lib/issueFilter";
import { isStandaloneTicket } from "../lib/standaloneTicket";
import { ClosedOnGithubCard, CommentBox, DeliveryCard, HandOffCard, NewTaskDialog, PublishCard, StuckCard, TaskActions } from "./TaskActions";
import { isSpec } from "../lib/issueOrder";
import { SpecPanel } from "./SpecViews";
import { BoardPage, boardSpecs } from "./SpecBoard";
import { Dialog } from "../components/Dialog";
import { Count, PageHeader } from "../components/PageHeader";
import { MENU_ROW, MENU_SELECT, MenuButton, MenuRow } from "../components/MenuButton";
import { Toggle } from "../components/Toggle";
import { ActionButton } from "../components/ActionButton";
import { ErrorLine } from "../components/Callout";
import { errorText, useAction } from "../lib/useAction";
import { TaskStatus } from "../components/TaskStatus";
import { taskStatus, toneText } from "../lib/taskStatus";
import { boardIssues, NEEDS_YOU, parseBoard, standaloneOnStages, withOpen, type DeliverySummary } from "../lib/specViews";
import { PriorityControl } from "../components/PriorityControl";
import { hasPriority } from "../lib/priority";
import { agentInGroup, groupAgents, groupProjects, inGroup, projectsOf, teamOf } from "../lib/team";
import { OpenIssue, useIssueClick } from "../lib/openIssue";

/** Open or closed, as on GitHub: the green dot, or the purple check (grey when cancelled, like "not planned"). */
function StateIcon({ task: t, className }: { task: Task; className?: string }) {
  if (t.state === "open") return <CircleDot className={cx(className, toneText(taskStatus(t.status).tone))} aria-label="Open" />;
  return <CircleCheck className={cx(className, t.status === "cancelled" ? "text-fg-3" : "text-merged")} aria-label="Closed" />;
}

function LabelChip({ name }: { name: string }) {
  return <span className="inline-flex items-center rounded-full border border-line-strong bg-white/[0.04] px-2 py-px font-sans text-[11px] text-fg-2">{name}</span>;
}

export default function TasksPage() {
  const { id: routeId } = useParams();
  const navigate = useNavigate();
  const { items: tasks, failed: tasksFailed } = useTasks();
  const { items: agentList, failed: agentsFailed } = useAgents();
  const agents = useMemo(() => agentList ?? [], [agentList]);
  // Which projects have a GitHub repo: only their Loft issues can be published there.
  const repoList = useRepos().items;
  const repos = useMemo(() => Object.fromEntries((repoList ?? []).filter((r) => r.github).map((r) => [r.name, r.github!])), [repoList]);
  // The filters live in the URL (lib/issueFilters), so back/forward, reload and shared links keep them.
  // A click is a history step; typing replaces the entry, once it pauses.
  const [params, setParams] = useSearchParams();
  const filters = useMemo(() => parseFilters(params), [params]);
  // The board (see ./SpecBoard): its open issue is `open=<id>`, or the route of an old `/issues/:id` link. An old `?view=specs` is ignored.
  const setFilter = useCallback(
    (change: Partial<IssueFilters>, replace = false) => setParams((cur) => withFilters(cur, change), { replace }),
    [setParams],
  );
  const [deliveries, setDeliveries] = useState<DeliverySummary[]>([]);
  const [deliveriesLoaded, setDeliveriesLoaded] = useState(false);
  const loadDeliveries = useCallback(() => { api.deliverySummaries().then(setDeliveries).catch(() => {}).finally(() => setDeliveriesLoaded(true)); }, []);
  useEffect(() => { loadDeliveries(); }, [loadDeliveries]);
  const [query, setQuery] = useState(filters.q);
  // Back/forward to another search shows it in the box.
  useEffect(() => setQuery(filters.q), [filters.q]);
  useEffect(() => {
    if (query.trim() === filters.q) return;
    const id = setTimeout(() => setFilter({ q: query }, true), 300);
    return () => clearTimeout(id);
  }, [query, filters.q, setFilter]);
  const { source, mine, closed: showClosed } = filters;
  const [creating, setCreating] = useState(false);

  const [syncing, setSyncing] = useState(false);
  // The last read of GitHub, so the list can say why GitHub's issues aren't there (rate limit, no repo...).
  const [mirror, setMirror] = useState<MirrorSync | null>(null);
  // Opening the list, and the refresh button, read the projects' GitHub issues; changes arrive as events.
  const sync = useCallback(() => {
    setSyncing(true);
    api.syncIssues().then(setMirror).catch(() => {}).finally(() => setSyncing(false));
  }, []);
  useEffect(sync, [sync]);

  useServerEvents(
    useCallback((e: ServerEvent) => {
      // The board and a spec's Delivery panel reload the Deliveries once after a burst of changes, and after the stream lagged (`resync`).
      if (e.type === "task" || e.type === "delivery" || e.type === "resync") {
        clearTimeout(reload.current);
        reload.current = setTimeout(loadDeliveries, 1500);
      }
    }, [loadDeliveries]),
  );
  const reload = useRef<ReturnType<typeof setTimeout>>(undefined);
  useEffect(() => () => clearTimeout(reload.current), []);

  const agentById = useMemo(() => new Map(agents.map((a) => [a.id, a])), [agents]);
  const projects = useMemo(() => [...new Set((tasks ?? []).map((t) => t.project).filter(Boolean))].sort(), [tasks]);
  const teams = useMemo(() => [...new Set(agents.map(teamOf).filter(Boolean))].sort((a, b) => a.localeCompare(b)), [agents]);
  // Coming from an agent (the Issues tab passes `from`): its group, in place of `from`, once.
  const from = params.get("from");
  useEffect(() => {
    if (!from || !agents.length) return;
    const groupOf = (id: string) => {
      const a = agentById.get(id);
      return a ? teamOf(a) : "";
    };
    setParams((cur) => resolveFrom(cur, groupOf) ?? cur, { replace: true });
  }, [from, agents.length, agentById, setParams]);
  // A group, agent or project the URL names that doesn't exist (any more) is ignored, once the lists are in.
  const group = agents.length && !teams.includes(filters.group) ? "" : filters.group;
  const groupProjectList = useMemo(() => groupProjects(group, agents, projects), [group, agents, projects]);
  const groupAgentList = useMemo(() => groupAgents(group, agents), [group, agents]);
  // An agent outside the picked group is ignored, like an unknown one.
  const agentId = agents.length ? agentInGroup(filters.agent, group, agents) : filters.agent;
  const project = tasks && !groupProjectList.includes(filters.project) ? "" : filters.project;
  // Every filter but the agent: the board matches an agent on its own (a spec's, or its Delivery's, see boardSpecs).
  const anyAgent = useMemo(() => {
    return filterIssues(tasks ?? [], filters.q, source).filter((t) => (!group || inGroup(t, group, agents)) && (!project || t.project === project) && (!mine || createdByMe(t, mirror?.login)));
  }, [tasks, filters.q, group, agents, project, mine, source, mirror?.login]);
  const filtered = useMemo(() => anyAgent.filter((t) => !agentId || t.agent_id === agentId), [anyAgent, agentId]);

  const openId = params.get("open") ?? routeId ?? null;
  const selected = tasks?.find((t) => t.id === openId) ?? null;
  const up = params.get("up");
  const openOnBoard = useCallback((id: string | null, from?: string) => navigate({ pathname: "/issues", search: withOpen(params, id, from).toString() }), [navigate, params]);
  const to = (id: string): To => ({ pathname: "/issues", search: withOpen(params, id).toString() });
  const detail = selected ? (
    <TaskDetail task={selected} tasks={tasks ?? []} agents={agents} agentById={agentById} repos={repos} deliveries={deliveries} reloadDeliveries={loadDeliveries} to={to}
      openTicket={(id) => openOnBoard(id, selected.id)}
      onClose={() => openOnBoard(null)} onBack={up && tasks?.some((t) => t.id === up) ? () => openOnBoard(up) : undefined} />
  ) : openId ? (
    <IssueWaiting loaded={!!tasks} failed={tasksFailed} onClose={() => openOnBoard(null)} />
  ) : null;
  const unread = filtered.filter((t) => NEEDS_YOU.includes(t.status)).length;
  // The stage columns: the specs, and the standalone tickets whose Delivery started (which leave the Issues column, see boardIssues).
  const specs = useMemo(() => anyAgent.filter((t) => isSpec(t) || standaloneOnStages(t, deliveries)), [anyAgent, deliveries]);
  const kept = useMemo(() => boardSpecs(specs, deliveries, tasks ?? [], parseBoard(params), agentId), [specs, deliveries, tasks, params, agentId]);
  const issues = useMemo(() => boardIssues(filtered, deliveries, deliveriesLoaded, parseBoard(params), showClosed), [filtered, deliveries, deliveriesLoaded, params, showClosed]);
  const count = `${issues.length} issues · ${kept.length === specs.length ? specs.length : `${kept.length} of ${specs.length}`} ${specs.some((t) => !isSpec(t)) ? "specs and tickets" : "specs"}`;

  // The filters the Issues and the specs share, in the toolbar's Filter menu (the board's own options are in its View menu).
  const filterMenu = (
    <MenuButton label="Filter" icon={<ListFilter className="size-3.5" />} set={[source !== "all", group, project, agentId, mine].filter(Boolean).length}>
      <MenuRow label="Source">
        <select value={source} onChange={(e) => setFilter({ source: e.target.value as Source })} className={MENU_SELECT} aria-label="Source">
          {SOURCES.map((s) => <option key={s.key} value={s.key}>{s.label}</option>)}
        </select>
      </MenuRow>
      <MenuRow label="Group">
        <select value={group} onChange={(e) => setFilter({ group: e.target.value, project: "", agent: agentInGroup(agentId, e.target.value, agents) })} className={MENU_SELECT} aria-label="Group">
          <option value="">All groups</option>
          {teams.map((g) => <option key={g} value={g}>{g}</option>)}
        </select>
      </MenuRow>
      <MenuRow label="Project">
        <select value={project} onChange={(e) => setFilter({ project: e.target.value })} className={MENU_SELECT} aria-label="Project">
          <option value="">All projects</option>
          {groupProjectList.map((p) => <option key={p} value={p}>{p}</option>)}
        </select>
      </MenuRow>
      <MenuRow label="Agent">
        <select value={agentId} onChange={(e) => setFilter({ agent: e.target.value })} className={MENU_SELECT} aria-label="Agent">
          <option value="">All agents</option>
          {groupAgentList.map((a) => <option key={a.id} value={a.id}>{a.name}</option>)}
        </select>
      </MenuRow>
      <div className={MENU_ROW}><Toggle end label="Created by me" on={mine} onChange={(v) => setFilter({ mine: v })} /></div>
      {tasks && <p className="border-t border-line px-2.5 pb-0.5 pt-2 font-mono text-[11px] text-fg-3">{count}</p>}
    </MenuButton>
  );

  // The page's header.
  const header = (
    <div className="px-5 max-md:px-4">
      <PageHeader
        title="Issues"
        counts={tasks ? (
          <>
            {unread > 0 && <Count tone="warn">{unread} need you</Count>}
            <Count>{tasks.filter((t) => !["done", "cancelled"].includes(t.status)).length} open</Count>
          </>
        ) : (
          // No count until the issues load: a skeleton bar while they do, nothing when they failed.
          !tasksFailed && <span className="skeleton h-3 w-16 rounded-md" aria-label="Loading the count" />
        )}
        subtitle="Specs, tickets and GitHub issues from every project, by stage. Open a spec to follow its Delivery."
        actions={<>
          <label className="flex w-60 min-w-0 items-center gap-2 rounded-xl border border-line-strong bg-ink-850 px-3 py-1.5 max-md:w-full max-md:basis-full">
            <Search className="size-3.5 text-fg-3" />
            <input value={query} onChange={(e) => setQuery(e.target.value)} placeholder="Search issues, or #42" aria-label="Search issues" className="w-full bg-transparent text-[13px] outline-none placeholder:text-fg-3" />
          </label>
          <button className="btn" onClick={sync} title="Refresh from GitHub">
            <RefreshCw className={cx("size-3.5", syncing && "animate-spin")} /> Refresh
          </button>
          <button className="btn-primary" onClick={() => setCreating(true)} title="New Loft issue">
            <Plus className="size-3.5" /> New issue
          </button>
        </>}
      />
      {agentsFailed && <p className="mt-2 text-[12.5px] text-bad">Couldn't load agents: {agentsFailed}</p>}
    </div>
  );

  return (
    <div className="flex h-full flex-col overflow-hidden">
      {header}
      <div className="min-h-0 flex-1 overflow-hidden">
        {tasks === null ? <BoardWaiting failed={tasksFailed} /> : (
          <BoardPage filter={filterMenu} kept={kept} issues={issues} tasks={tasks} deliveries={deliveries} loaded={deliveriesLoaded} agentById={agentById} params={params} setParams={(n) => setParams(n)} openSpec={(id) => openOnBoard(id)} openTicket={(id) => openOnBoard(id)} />
        )}
      </div>
      {openId && <Dialog title="Issue" size="page" onClose={() => openOnBoard(null)}>{detail}</Dialog>}
      {creating && <NewTaskDialog agents={agents} projects={projects} onClose={() => setCreating(false)} />}
    </div>
  );
}

/** A Loft issue in a modal over another page (the chat's, #886): the board's modal, with a link to the Issues page.
 *  Links to other issues open them in it; Cmd/Ctrl-click still opens the Issues page in a new tab. */
export function IssueModal({ id: first, onClose }: { id: string; onClose: () => void }) {
  const [id, setId] = useState(first);
  useEffect(() => setId(first), [first]);
  const { items: tasks, failed: tasksFailed } = useTasks();
  const agents = useAgents().items ?? [];
  const agentById = new Map(agents.map((a) => [a.id, a]));
  const repoList = useRepos().items;
  const repos = Object.fromEntries((repoList ?? []).filter((r) => r.github).map((r) => [r.name, r.github!]));
  const [deliveries, setDeliveries] = useState<DeliverySummary[]>([]);
  const loadDeliveries = useCallback(() => { api.deliverySummaries().then(setDeliveries).catch(() => {}); }, []);
  useEffect(loadDeliveries, [loadDeliveries]);
  const t = tasks?.find((x) => x.id === id);
  return (
    <Dialog title="Issue" size="page" onClose={onClose}>
      <OpenIssue.Provider value={setId}>
        {t ? (
          <TaskDetail task={t} tasks={tasks ?? []} agents={agents} agentById={agentById} repos={repos} deliveries={deliveries} reloadDeliveries={loadDeliveries}
            to={(x) => `/issues/${x}`} openTicket={setId} onClose={onClose} inIssues={false} />
        ) : (
          <IssueWaiting loaded={!!tasks} failed={tasksFailed} onClose={onClose} />
        )}
      </OpenIssue.Provider>
    </Dialog>
  );
}

/** An issue's page. In the board it's the modal over it: `onClose` is its ✕, `onBack` the arrow to the spec it was opened from. `to` is where a link to another issue goes. Over another page (`inIssues` false) the header links to the Issues page. */
function TaskDetail({ task: t, tasks, agents, agentById, repos, deliveries, reloadDeliveries, to, openTicket, onClose, onBack, inIssues = true }: { task: Task; tasks: Task[]; agents: Agent[]; agentById: Map<string, Agent>; repos: Record<string, string>; deliveries: DeliverySummary[]; reloadDeliveries: () => void; to: (id: string) => To; openTicket: (id: string) => void; onClose?: () => void; onBack?: () => void; inIssues?: boolean }) {
  const [thread, setThread] = useState<TaskComment[] | null>(null);
  const [threadError, setThreadError] = useState<string | null>(null);
  const [editAsked, setEditAsked] = useState(0);
  // Links keep the list's filters (they're in the URL).
  const { search } = useLocation();
  useEffect(() => {
    setThread(null);
    setThreadError(null);
    api.taskComments(t.id).then(setThread, (e) => (setThreadError(`Couldn't load the thread: ${errorText(e)}. Close and open the issue again to retry.`), setThread([])));
  }, [t.id]);
  // A finished issue's result was waiting in Needs you: opening it is looking at it.
  const done = t.status === "done";
  useEffect(() => {
    if (done) api.issueOpened(t.id).catch(() => {});
  }, [t.id, done]);
  useServerEvents(
    useCallback(
      (e: ServerEvent) => {
        if (e.type === "task_comment" && e.comment.task_id === t.id)
          // A comment approved or kept comes back with its new GitHub state: replace it in place.
          setThread((th) => (!th ? th : th.some((c) => c.id === e.comment.id) ? th.map((c) => (c.id === e.comment.id ? e.comment : c)) : [...th, e.comment]));
      },
      [t.id],
    ),
  );

  const agent = t.agent_id ? agentById.get(t.agent_id) : undefined;
  const creator = t.created_by === "user" ? "you" : t.created_by === "github" ? (t.github?.author ? `@${t.github.author} on GitHub` : "GitHub") : agentById.get(t.created_by)?.name ?? "an agent";
  const parent = t.parent_id ? tasks.find((x) => x.id === t.parent_id) : undefined;
  const subtasks = tasks.filter((x) => x.parent_id === t.id);
  const deps = t.depends_on.map((id) => tasks.find((x) => x.id === id)).filter((x): x is Task => !!x);
  const blocking = tasks.filter((x) => x.depends_on.includes(t.id));
  const parentClick = useIssueClick(parent?.id ?? "");
  // A spec or a ticket has a Priority (the Delivery builds by it); other issues keep theirs in the facts.
  const prioritised = hasPriority(t.labels);

  return (
    <div className="mx-auto max-w-[820px] space-y-6 px-6 py-6">
      <div className="flex flex-wrap items-center gap-x-4 gap-y-1 empty:hidden">
        {onBack && (
          <button onClick={onBack} className="inline-flex items-center gap-1 font-mono text-[11px] text-fg-3 hover:text-fg">
            <ArrowLeft className="size-3" /> Back to the spec
          </button>
        )}
        {!onClose && (
          <Link to={{ pathname: "/issues", search }} className="inline-flex items-center gap-1 font-mono text-[11px] text-fg-3 hover:text-fg lg:hidden">
            <ArrowLeft className="size-3" /> All issues
          </Link>
        )}
        {onClose && (
          <button onClick={onClose} className="btn-ghost -mr-2 ml-auto size-7 justify-center p-0" aria-label="Close" title="Close (Esc)">
            <X className="size-4" />
          </button>
        )}
      </div>
      <header className="space-y-2">
        {parent && (
          <Link to={to(parent.id)} onClick={parentClick} className="inline-flex items-center gap-1 font-mono text-[11px] text-fg-3 hover:text-fg">
            {isSpec(parent) && parent.github ? `Part of spec #${parent.github.number}: ${parent.title}` : `Part of ${parent.title}`} <ChevronRight className="size-3" />
          </Link>
        )}
        <h1 className="text-[22px] font-medium leading-snug tracking-tight">{t.title}</h1>
        <div className="flex flex-wrap items-center gap-2 font-mono text-[11px]">
          <span className={cx("inline-flex items-center gap-1 rounded-full px-2 py-0.5 font-sans text-[12px] font-medium text-ink-950", t.state === "open" ? "bg-good" : t.status === "cancelled" ? "bg-fg-3" : "bg-merged")}>
            {t.state === "open" ? <CircleDot className="size-3" /> : <CircleCheck className="size-3" />}
            {t.state === "open" ? "Open" : t.status === "cancelled" ? "Closed · not planned" : "Closed"}
          </span>
          <TaskStatus status={t.status} variant="chip" />
          {!prioritised && t.priority !== "normal" && <span className={cx("chip", (t.priority === "high" || t.priority === "urgent") && "text-warn")}>{t.priority}</span>}
          {t.project && <span className="chip">{t.project}</span>}
          {t.github && (
            <a href={t.github.url} target="_blank" rel="noreferrer" className="chip gap-1 hover:text-fg" title={`Mirrors ${t.github.repo}#${t.github.number} on GitHub (${t.github.state} there)`}>
              {t.github.repo}#{t.github.number} <ExternalLink className="size-3" />
            </a>
          )}
          {!inIssues && (
            <Link to={`/issues/${t.id}`} className="chip gap-1 hover:text-fg" title="Open this issue on the Issues page">
              Open in Issues <ChevronRight className="size-3" />
            </Link>
          )}
          <span className="text-fg-3">created by {creator} · {relTime(t.created_at)}</span>
          {t.due_at && <span className="text-fg-3">· due {fmtDate(t.due_at)}</span>}
        </div>
        {!t.github && (t.labels.length > 0 || t.owner) && (
          <div className="flex flex-wrap items-center gap-x-6 gap-y-2 pt-1">
            {t.labels.length > 0 && (
              <div className="flex flex-wrap items-center gap-1">
                <span className="eyebrow mr-1">Labels</span>
                {t.labels.map((l) => <LabelChip key={l} name={l} />)}
              </div>
            )}
            {t.owner && (
              <div className="flex items-center gap-1.5 text-[12.5px] text-fg-2">
                <span className="eyebrow mr-1">Owner</span>
                <GithubUser login={t.owner} size={16} />
              </div>
            )}
          </div>
        )}
        {prioritised && (
          <div className="pt-2">
            <PriorityControl value={t.priority} github={!!t.github} save={(priority) => api.updateTask(t.id, { priority })} />
          </div>
        )}
        <div className="pt-2">
          <TaskActions task={t} agents={agents} edit={editAsked} projects={[...new Set([...Object.keys(repos), ...agents.flatMap(projectsOf)])].sort()} />
        </div>
      </header>

      {t.state === "open" && t.github?.state === "closed" && ["in_progress", "blocked", "waiting_approval"].includes(t.status) && <ClosedOnGithubCard task={t} />}
      {(t.status === "blocked" || t.status === "failed") && <StuckCard task={t} agents={agents} />}
      {isSpec(t) && <SpecPanel key={t.id} spec={t} tasks={tasks} deliveries={deliveries} agentById={agentById} openTicket={openTicket} reload={reloadDeliveries} />}
      {isStandaloneTicket(t) && <DeliveryCard key={t.id} task={t} agentById={agentById} />}
      {t.state === "open" && !t.agent_id && !isSpec(t) && !isStandaloneTicket(t) && agents.length > 0 && <HandOffCard key={t.id} task={t} agents={agents} />}
      {t.state === "open" && !t.github && <PublishCard task={t} repo={repos[t.project]} onEdit={() => setEditAsked((n) => n + 1)} />}
      {t.github && <OwnedBy task={t} agent={agent} deps={deps} prioritised={prioritised} />}

      {agent && (
        <Link to={`/agents/${agent.id}`} className="panel flex items-center gap-3 p-3 transition-colors hover:bg-white/[0.03]">
          <Sticker avatar={agent.avatar} lead={agent.role === "lead"} shared={!!agent.shared_by} size={36} />
          <div className="min-w-0 flex-1">
            <div className="text-[13.5px]">{agent.name}</div>
            <div className="truncate font-mono text-[11px] text-fg-3">{agent.running ? agent.status_text || "Working…" : "Open conversation"}</div>
          </div>
          <MessageSquare className="size-4 text-fg-3" />
        </Link>
      )}

      {t.error && !["done", "blocked", "failed"].includes(t.status) && <Block title="Problem" tone="text-bad" text={t.error} />}
      {t.summary && <Block title="Summary" text={t.summary} />}
      {t.note && t.status !== "done" && <Block title="Latest progress" text={t.note} />}
      {t.description && <Block title="Description" text={t.description} />}

      {(subtasks.length > 0 || deps.length > 0 || blocking.length > 0) && (
        <div className="grid gap-4 sm:grid-cols-2">
          {subtasks.length > 0 && <TaskLinks title="Sub-issues" tasks={subtasks} to={to} />}
          {deps.length > 0 && <TaskLinks title="Blocked by" tasks={deps} to={to} />}
          {blocking.length > 0 && <TaskLinks title="Blocking" tasks={blocking} to={to} />}
        </div>
      )}

      <section>
        <div className="eyebrow mb-3">Thread</div>
        <ErrorLine error={threadError} className="mb-3" />
        {thread === null ? (
          <div className="space-y-2" aria-busy="true" aria-label="Loading the thread">
            <div className="skeleton h-14 rounded-xl" />
            <div className="skeleton h-14 rounded-xl" />
          </div>
        ) : thread.length === 0 ? (
          !threadError && <div className="text-[13px] text-fg-3">Nothing yet. Comments, progress notes and status changes show up here.</div>
        ) : (
          <ol className="space-y-3">
            {thread.map((c) => <ThreadEntry key={c.id} c={c} agent={c.author === "user" ? undefined : agentById.get(c.author)} agents={agents} />)}
          </ol>
        )}
        <div className="mt-4">
          <CommentBox task={t} agent={agent} agents={agents} />
        </div>
      </section>
    </div>
  );
}

/** The board with no issues yet: columns of skeleton cards shaped like the board's while the list loads, its error with Try again when it failed. */
function BoardWaiting({ failed }: { failed: string | null }) {
  if (failed)
    return (
      <div className="flex flex-wrap items-center gap-3 px-4 py-4">
        <ErrorLine error={`Couldn't load the issues: ${failed}`} className="min-w-0 flex-1" />
        <button type="button" className="btn text-[12.5px]" onClick={() => tasksList.reload()}>Try again</button>
      </div>
    );
  return (
    <div className="grid h-full grid-cols-5 gap-3 overflow-hidden px-4 pb-4 pt-3 max-xl:grid-cols-2 max-md:flex max-md:flex-col" aria-busy="true" aria-label="Loading the issues">
      {[3, 2, 2, 1, 2].map((cards, col) => (
        <section key={col} className={cx("flex min-w-[240px] flex-col gap-2 rounded-2xl border border-line bg-ink-900/60 p-2", col > 1 && "max-xl:hidden")}>
          <div className="skeleton mx-1 my-1 h-3 w-20 rounded-md" />
          {Array.from({ length: cards }, (_, n) => (
            <div key={n} className="panel space-y-2 p-3">
              <div className="skeleton h-4 w-5/6 rounded-md" />
              <div className="skeleton h-3 w-1/2 rounded-md" />
            </div>
          ))}
        </section>
      ))}
    </div>
  );
}

/** An issue modal with no issue yet: skeleton rows shaped like one while the list loads, its error when it failed, else that it's gone.
 * Its ✕ is TaskDetail's: on a phone the modal fills the screen, and it's the only way out. */
function IssueWaiting({ loaded, failed, onClose }: { loaded: boolean; failed: string | null; onClose: () => void }) {
  const close = (
    <div className="flex px-6 pt-4">
      <button onClick={onClose} className="btn-ghost -mr-2 ml-auto size-7 justify-center p-0" aria-label="Close" title="Close (Esc)">
        <X className="size-4" />
      </button>
    </div>
  );
  if (loaded) return <>{close}<div className="p-10 text-center text-[13px] text-fg-3">This Loft issue no longer exists.</div></>;
  if (failed) return <>{close}<div className="p-10"><ErrorLine error={`Couldn't load the issue: ${failed}. Close and open it again to retry.`} /></div></>;
  return (
    <>
      {close}
      <div className="mx-auto max-w-[820px] space-y-6 px-6 py-6" aria-busy="true" aria-label="Loading the issue">
        <div className="space-y-3">
          <div className="skeleton h-8 w-3/4 rounded-md" />
          <div className="skeleton h-4 w-1/3 rounded-md" />
        </div>
        <div className="space-y-2">
          <div className="skeleton h-4 rounded-md" />
          <div className="skeleton h-4 rounded-md" />
          <div className="skeleton h-4 w-5/6 rounded-md" />
          <div className="skeleton h-4 w-2/3 rounded-md" />
        </div>
      </div>
    </>
  );
}

function Fact({ label, children }: { label: string; children: React.ReactNode }) {
  return (
    <div className="flex items-center justify-between gap-3 py-1.5 text-[13px]">
      <span className="text-fg-3">{label}</span>
      <span className="flex min-w-0 flex-wrap items-center justify-end gap-1.5 text-fg-2">{children}</span>
    </div>
  );
}

/** A mirrored issue's fields, split by who owns them: GitHub (edits go there) and Loft (never sent). A spec's or a ticket's
 *  priority (`prioritised`) has its own control and is a GitHub label, so it isn't listed here. */
function OwnedBy({ task: t, agent, deps, prioritised }: { task: Task; agent?: Agent; deps: Task[]; prioritised: boolean }) {
  const g = t.github!;
  const open = deps.filter((d) => d.state === "open").length;
  return (
    <div className="grid gap-3 sm:grid-cols-2">
      <section className="panel p-4">
        <div className="eyebrow mb-2">On GitHub · {g.repo}#{g.number}</div>
        <Fact label="State">{g.state === "open" ? <><CircleDot className="size-3.5 text-good" /> Open</> : <><CircleCheck className="size-3.5 text-merged" /> Closed</>}</Fact>
        <Fact label="Labels">{t.labels.length ? t.labels.map((l) => <LabelChip key={l} name={l} />) : <span className="text-fg-3">none</span>}</Fact>
        <Fact label="Owner">{t.owner ? <GithubUser login={t.owner} size={16} /> : <span className="text-fg-3">nobody</span>}</Fact>
        <Fact label="Blocked by">{deps.length ? `${open} open of ${deps.length}` : <span className="text-fg-3">nothing</span>}</Fact>
        <div className="mt-2 font-mono text-[10.5px] text-fg-3">Title, description, labels, owner, open/closed and links live on GitHub; edits here go there.</div>
      </section>
      <section className="panel p-4">
        <div className="eyebrow mb-2">In Loft</div>
        <Fact label="Status"><TaskStatus status={t.status} /></Fact>
        <Fact label="Agent">{agent ? <><Sticker avatar={agent.avatar} lead={agent.role === "lead"} shared={!!agent.shared_by} size={18} /> {agent.name}</> : <span className="text-fg-3">nobody yet</span>}</Fact>
        {!prioritised && <Fact label="Priority">{t.priority}</Fact>}
        <Fact label="When done">closes #{g.number} on GitHub</Fact>
        <div className="mt-2 font-mono text-[10.5px] text-fg-3">{prioritised ? "Who works on it, its progress and notes stay in Loft. Its priority is a label on GitHub too." : "Who works on it, its progress, priority and notes stay in Loft."}</div>
      </section>
    </div>
  );
}

function Block({ title, text, tone }: { title: string; text: string; tone?: string }) {
  return (
    <section>
      <div className={cx("eyebrow mb-2", tone)}>{title}</div>
      <div className="prose-chat text-fg-2">
        <Markdown remarkPlugins={[remarkGfm]}>{text}</Markdown>
      </div>
    </section>
  );
}

function TaskLinks({ title, tasks, to }: { title: string; tasks: Task[]; to: (id: string) => To }) {
  return (
    <section>
      <div className="eyebrow mb-2">{title}</div>
      <div className="space-y-1">
        {tasks.map((x) => <TaskLink key={x.id} task={x} to={to} />)}
      </div>
    </section>
  );
}

function TaskLink({ task: x, to }: { task: Task; to: (id: string) => To }) {
  return (
    <Link to={to(x.id)} onClick={useIssueClick(x.id)} className="flex items-center gap-2 rounded-lg px-2 py-1.5 text-[13px] hover:bg-white/[0.03]">
      <StateIcon task={x} className="size-3 shrink-0" />
      <span className="truncate">{x.title}</span>
    </Link>
  );
}

function ThreadEntry({ c, agent, agents }: { c: TaskComment; agent?: Agent; agents: Agent[] }) {
  const name = c.author === "user" ? "You" : agent?.name ?? c.meta.author_name ?? "Agent";
  const gh = c.meta.github?.state;
  const when = fmtDateTime(c.created_at);
  if (c.kind === "status") {
    const extra = c.meta.summary || c.meta.error;
    return (
      <li className="flex gap-3 pl-1">
        <TaskStatus status={c.meta.status} variant="dot" className="mt-1.5" />
        <div className="min-w-0 flex-1">
          <div className="font-mono text-[11.5px] text-fg-2">
            {c.text} <span className="text-fg-3">· {when}</span>
          </div>
          {extra && (
            <div className={cx("prose-chat mt-1 text-[13px]", c.meta.error ? "text-bad" : "text-fg-2")}>
              <Markdown remarkPlugins={[remarkGfm]}>{extra}</Markdown>
            </div>
          )}
        </div>
      </li>
    );
  }
  return (
    <li className="flex gap-3">
      {agent ? (
        <Sticker avatar={agent.avatar} lead={agent.role === "lead"} shared={!!agent.shared_by} size={26} />
      ) : c.author === "github" ? (
        <span className="flex size-[26px] shrink-0 items-center justify-center rounded-full bg-white/[0.08] font-mono text-[10px] text-fg-2">gh</span>
      ) : (
        <span className="flex size-[26px] shrink-0 items-center justify-center rounded-full bg-accent/15 font-mono text-[11px] text-accent">you</span>
      )}
      <div className={cx("min-w-0 flex-1 rounded-xl border px-3 py-2", c.kind === "note" ? "border-line bg-transparent" : "border-line-strong bg-ink-850")}>
        <div className="mb-1 flex items-center gap-1.5 font-mono text-[10.5px] text-fg-3">
          {c.kind === "note" && <NotebookPen className="size-3" />}
          <span className="text-fg-2">{name}</span>
          <span>· {c.kind === "note" ? "progress note" : "comment"}</span>
          {c.meta.private && <span className="text-warn">· private</span>}
          {gh === "pending" && <span className="text-warn">· not on GitHub yet{c.meta.github?.auto ? " (auto-approved, posting)" : ""}</span>}
          {gh === "posted" && <span className="text-good">· on GitHub{c.meta.github?.auto ? ", auto-approved" : ""}</span>}
          {gh === "kept" && <span>· kept in Loft</span>}
          {gh === "from_github" && <span>· from GitHub</span>}
          <span>· {when}</span>
        </div>
        <div className="prose-chat text-[13.5px]">
          <Markdown remarkPlugins={[remarkGfm]} components={{ a: (p) => <MentionChip {...p} agents={agents} /> }}>{linkMentions(c.text, agents)}</Markdown>
        </div>
        {gh === "pending" && !c.meta.github?.auto && <Approval c={c} />}
      </div>
    </li>
  );
}

/** A link in a thread entry: an @mention of an agent (see `linkMentions`) is its chip, which opens its chat. */
function MentionChip({ href, title, children, agents }: { href?: string; title?: string; children?: ReactNode; agents: Agent[] }) {
  const a = title === MENTION_TITLE ? agents.find((x) => href === `/agents/${encodeURIComponent(x.id)}`) : undefined;
  if (!a) return <a href={href} title={title}>{children}</a>;
  return (
    <Link to={href!} className="inline-flex items-center gap-1 rounded-full border border-line bg-white/[0.04] py-px pl-0.5 pr-2 align-middle text-[12.5px] !text-fg !no-underline hover:border-line-strong hover:bg-white/[0.08]" title={`Open ${a.name}'s chat`}>
      <Sticker avatar={a.avatar} lead={a.role === "lead"} shared={!!a.shared_by} size={16} />
      {children}
    </Link>
  );
}

/** Approve (optionally after editing) or Keep in Loft, for a comment waiting to go to GitHub. */
function Approval({ c }: { c: TaskComment }) {
  const [editing, setEditing] = useState<string | null>(null);
  const approve = useAction();
  const keep = useAction();
  const busy = approve.busy || keep.busy;
  // One error line for both: the last action's.
  const run = (a: ReturnType<typeof useAction>, f: () => Promise<unknown>) => {
    approve.setError(null);
    keep.setError(null);
    a.run(f);
  };
  return (
    <div className="mt-2 space-y-2 border-t border-line pt-2">
      {editing !== null && (
        <textarea value={editing} onChange={(e) => setEditing(e.target.value)} rows={3} aria-label="Text to post" className="w-full resize-y rounded-lg border border-line-strong bg-ink-900 px-2.5 py-1.5 text-[13px] outline-none" />
      )}
      <div className="flex flex-wrap items-center gap-2">
        <ActionButton pending={approve.busy} pendingLabel="Posting…" disabled={busy} onClick={() => run(approve, () => api.approveComment(c.task_id, c.id, editing ?? undefined))}>
          {editing === null ? "Approve" : "Post edited"}
        </ActionButton>
        {editing === null && <button className="btn" disabled={busy} onClick={() => setEditing(c.text)}>Edit first</button>}
        <ActionButton variant="ghost" pending={keep.busy} pendingLabel="Saving…" disabled={busy} onClick={() => run(keep, () => api.keepComment(c.task_id, c.id))}>Keep in Loft</ActionButton>
        <ErrorLine error={approve.error ?? keep.error} />
      </div>
    </div>
  );
}
