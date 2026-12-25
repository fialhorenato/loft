import { Fragment, useEffect, useRef, useState } from "react";
import { useLocation } from "react-router";
import { ArrowDown, ArrowUp, ChevronRight, TriangleAlert } from "lucide-react";
import { api, type CleanAnyway, type CleanItem, type CleanLog, type GitCheck, type LeftProcess, type MeasuredSizes, type WorkspaceSizes } from "../lib/api";
import { fmtDuration } from "../lib/time";
import { cx, fmtBytes } from "../lib/format";
import { afterSafeCheck, userClean, anywayFiles, cleanProgress, sizesAge, withSizes, statusTone, unticksAfter, canCheck, cleanFilterAgent, cleanOwner, cleanState, unlockToCheck, cleanType, filterClean, chosenRows, gitCheckText, inBatches, initialFilter, initialTicks, notesHighlight, notesOver, notesWarnText, reasonLines, selectable, sortClean, tickable, type CleanFilter, type CleanSort } from "../lib/clean";
import { Callout, ErrorLine } from "../components/Callout";
import { ActionButton } from "../components/ActionButton";
import { ConfirmDialog } from "../components/Dialog";
import { errorText, useAction } from "../lib/useAction";
import { relTime } from "../lib/time";
import { CleanLogView, CopyCommands, EQUIVALENT } from "../components/CleanLog";
import { usePoll } from "../hooks/usePoll";
import { Count, PageHeader } from "../components/PageHeader";

/** Clean: every agent's workspace items in a full-screen table at `/settings/mac/clean` (the old `/settings/clean` too), to filter, tick and delete. */
export default function CleanPage() {
  const [s, setS] = useState<WorkspaceSizes | null>(null);
  const [left, setLeft] = useState<Record<string, LeftProcess[]>>({});
  const stop = useAction();
  // The agent whose processes were last stopped: its row shows the spinner and the error.
  const [stopping, setStopping] = useState<string | null>(null);
  const [table, setTable] = useState<Picker | null>(null);
  const [shown, setShown] = useState<CleanLog | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [checking, setChecking] = useState(true);
  // The git checks running on the table's clones, for the status line.
  const [git, setGit] = useState<Round | null>(null);
  // How old the table's sizes are, and whether old ones are being measured again.
  const [sizes, setSizes] = useState<MeasuredSizes | null>(null);
  const name = (id: string) => cleanOwner(s?.agents, id);
  // Needs you links here with `?agent=<id>` for an agent whose notes/ + scratch/ passed the warning.
  const search = useLocation().search;
  const checkSpace = async () => {
    setChecking(true);
    // The old table's round may still run: the status line blanks only until the new items arrive and their round
    // reports through onProgress.
    setGit(null);
    setErr(null);
    try {
      // The sizes come first: the status line counts the workspaces while the preview measures them.
      const [{ items, ...m }, l] = await Promise.all([api.cleanPreview(), api.leftRunning(), api.workspaces().then(setS)]);
      setLeft(l);
      setSizes(m);
      const open = unlockToCheck(items);
      setTable({ items: open, ticked: initialTicks(open), listed: Date.now() });
    } catch (e) {
      setErr(errorText(e));
    } finally {
      setChecking(false);
    }
  };
  useEffect(() => {
    checkSpace();
  }, []);
  const stopThem = (id: string) => {
    setStopping(id);
    setErr(null);
    stop.run(async () => {
      await api.stopLeftRunning(id);
      await checkSpace();
    });
  };
  const confirm = async (paths: string[], anyway: CleanAnyway[] = []) => {
    if (!table) return;
    setFails(0);
    setShown({ at: new Date().toISOString(), what: "Clean", title: "Cleaning…", running: true, lines: [], skipped: [], freed_bytes: 0, removed: 0, failed: 0 });
    try {
      const l = await api.clean(undefined, paths, anyway);
      setShown(l);
      // The table shows what is left.
      setTable(null);
      await checkSpace();
    } catch (e) {
      setShown(null);
      setErr(errorText(e));
    }
  };
  // Old sizes are measured again in the background: once done, the rows show the new ones, ticks and checks kept.
  usePoll(sizes?.measuring && table ? () => api.workspaces().then(async (w) => {
    if (w.measuring) return;
    const { items, ...m } = await api.cleanPreview();
    setTable((t) => t && { ...t, items: withSizes(t.items, items) });
    setSizes(m);
  }).catch(() => {}) : null, 3000);
  // The log fills in as Loft removes each folder; an answer that lands after the clean ends is dropped, and so is a
  // daily sweep's, running alongside, before this clean's first step.
  // Six failed polls in a row (3 s): the log says it lost touch instead of spinning on.
  const [fails, setFails] = useState(0);
  usePoll(shown?.running ? () => api.cleanLog(false).then((l) => { setFails(0); setShown((cur) => (cur?.running && l.running && userClean(l) ? l : cur)); }).catch(() => setFails((n) => n + 1)) : null, 500);
  const tick = (paths: string[], on: boolean) =>
    setTable((t) => {
      if (!t) return t;
      const ticked = new Set(t.ticked);
      for (const p of paths) on ? ticked.add(p) : ticked.delete(p);
      return { ...t, ticked };
    });
  const busy = checking || shown?.running === true;
  return (
    <div className="flex h-full flex-col">
      <div className="mx-auto flex min-h-0 w-full max-w-[1400px] flex-1 flex-col gap-3 px-4 pb-5 sm:px-5">
        {/* The header keeps its own space under it: no gap after it. */}
        <div className="-mb-3">
          <PageHeader
            back={{ to: "/settings/mac#workspaces", label: "Settings · This Mac" }}
            title="Clean up"
            counts={s && <Count>{s.agents.length} workspaces · {fmtBytes(s.agents.reduce((n, a) => n + a.bytes, 0))}</Count>}
            subtitle="What each agent keeps on disk and what can go. Loft never deletes work that isn't pushed."
            actions={<span role="status" className="min-w-0 text-[12.5px] text-fg-3">{[cleanProgress(checking, s ? s.agents.length : null, git), sizesAge(sizes)].filter(Boolean).join(" · ")}</span>}
          />
        </div>
        {err && (table ? <Callout tone="bad" icon={<TriangleAlert />}>{err}</Callout> : <ErrorLine error={`Couldn't measure the workspaces: ${err}`} onRetry={checkSpace} />)}
        {!table && checking && <CleanSkeleton />}
        {table && <CleanTable onProgress={setGit} table={table} name={name} left={left} notes={{ over: notesOver(s), warn: s?.notes_warn_bytes ?? 0 }} search={search} stop={{ agent: stopping, busy: stop.busy, error: stop.error }} busy={busy} onTick={tick} onStop={stopThem} onConfirm={confirm} />}
      </div>
      {shown && <CleanLogView log={shown} name={name} lost={fails >= 6} onClose={() => setShown(null)} />}
    </div>
  );
}

/** The Clean table: the items listed, the paths ticked, and when they were listed (new sizes keep it). */
type Picker = { items: CleanItem[]; ticked: Set<string>; listed: number };

/** A round of git checks: how many are done of how many, and whether it's Check git on all (which holds the filters). */
type Round = { done: number; total: number; all?: boolean };

/** A bar where a value will appear. */
const Bar = ({ w }: { w: string }) => <span aria-hidden className={cx("skeleton block h-3 max-w-full rounded-md", w)} />;

/** The rows' widths of the skeleton table: agent, item, size, status. */
const SKELETON = [["w-24", "w-28", "w-14", "w-16"], ["w-20", "w-44", "w-12", "w-16"], ["w-24", "w-36", "w-14", "w-16"], ["w-16", "w-48", "w-12", "w-16"], ["w-24", "w-32", "w-14", "w-16"]];

/** Clean while it measures: the filters, held, over a table of skeleton rows. */
function CleanSkeleton() {
  return (
    <div className="flex min-h-0 flex-1 flex-col gap-2" aria-busy>
      <div className="flex flex-wrap items-center gap-2 text-[12.5px] text-fg-2">
        <select className="input min-w-0 flex-1 sm:w-48 sm:flex-none" aria-label="Agent" disabled><option>All agents</option></select>
        <select className="input min-w-0 flex-1 sm:w-48 sm:flex-none" aria-label="Type" disabled><option>All types</option></select>
        <label className="flex items-center gap-1.5 opacity-40"><input type="checkbox" disabled />Deletable only</label>
      </div>
      <div className="overflow-hidden rounded-xl border border-line">
        <table className="w-full table-fixed text-left text-[12.5px]">
          <thead className="text-[11.5px] uppercase tracking-wide text-fg-3">
            <tr>{["Agent", "Item", "Size", "Status"].map((h, k) => <th key={h} className={cx("px-2 py-1.5 font-medium", k === 0 && "hidden sm:table-cell", k === 1 && "w-1/2")}>{h}</th>)}</tr>
          </thead>
          <tbody>
            {SKELETON.map((row, n) => (
              // The agent column shows from sm up, as in the table itself.
              <tr key={n} className="border-t border-line">{row.map((w, k) => <td key={k} className={cx("px-2 py-2.5", k === 0 && "hidden sm:table-cell")}><Bar w={w} /></td>)}</tr>
            ))}
          </tbody>
        </table>
      </div>
    </div>
  );
}

/** Every agent's top-level items in one table: agent, item, type, size, last change and status. Sort by size, agent or
 * last change; tick what to delete. A main clone opens up to its folders, loaded one level at a time. */
function CleanTable({ table, name, left, notes, search, stop, busy, onTick, onStop, onConfirm, onProgress }: {
  table: Picker;
  name: (id: string) => string;
  left: Record<string, LeftProcess[]>;
  /** The agents whose notes/ + scratch/ are past the warning, with what they take, and the warning in bytes. */
  notes: { over: Map<string, number>; warn: number };
  /** The page's query: `?agent=<id>` starts the Agent filter on that agent. */
  search: string;
  /** Stop them: the agent last stopped, whether it is going and its error. */
  stop: { agent: string | null; busy: boolean; error: string | null };
  busy: boolean;
  onTick: (paths: string[], on: boolean) => void;
  onStop: (agent: string) => void;
  onConfirm: (paths: string[], anyway?: CleanAnyway[]) => void;
  /** The git checks running, for the page's status line; null when none. */
  onProgress: (r: Round | null) => void;
}) {
  // Folders listed inside opened items, by path; null while loading.
  const [inside, setInside] = useState<Map<string, CleanItem[] | null>>(new Map());
  const [err, setErr] = useState<string | null>(null);
  // Check results by path; null while checking. Git runs after the table is shown, and a clone is ticked only once it is found safe.
  const [checks, setChecks] = useState<Map<string, GitCheck | null>>(new Map());
  const [sort, setSort] = useState<CleanSort>({ by: "size", desc: true });
  const [filter, setFilter] = useState<CleanFilter>(() => initialFilter(search));
  // Locked reasons opened to their full list, by path.
  const [more, setMore] = useState<Set<string>>(new Set());
  // The clone Delete anyway asks about, and the ignored files that go with it.
  const [anyway, setAnyway] = useState<{ item: CleanItem; files: string[] } | null>(null);
  // Delete selected asks first, like every other destructive action.
  const [asking, setAsking] = useState(false);
  const { items, ticked } = table;
  const toggle = (path: string, on: boolean) => onTick([path], on);
  // The git checks running: the first round on the table's clones, or Check git on all. Null when idle.
  const [round, setRound] = useState<Round | null>(null);
  useEffect(() => onProgress(round), [round]);
  const allBox = useRef<HTMLInputElement>(null);
  const open = async (i: CleanItem) => {
    const m = new Map(inside);
    if (m.has(i.path)) {
      m.delete(i.path);
      return setInside(m);
    }
    setInside(new Map(m).set(i.path, null));
    try {
      const { items } = await api.cleanFolders(i.agent, i.rel);
      setInside((cur) => new Map(cur).set(i.path, items));
    } catch (e) {
      setInside((cur) => { const n = new Map(cur); n.delete(i.path); return n; });
      setErr(errorText(e));
    }
  };
  const check = async (i: CleanItem) => {
    setChecks((cur) => new Map(cur).set(i.path, null));
    let c: GitCheck;
    try {
      c = await api.cleanCheck(i.agent, i.rel);
    } catch (e) {
      c = { state: "unknown", lines: [`Can't check: ${errorText(e)}`] };
    }
    setChecks((cur) => new Map(cur).set(i.path, c));
    // A safe result leaves the tick as it is; any other unticks the row.
    if (unticksAfter(c)) onTick([i.path], false);
  };
  // The table comes first, without any git: each clone's Status then shows its result when it arrives, and the page's
  // status line counts them. A new listing starts the round; new sizes for the same rows don't.
  useEffect(() => {
    let live = true;
    const todo = items.filter((i) => canCheck(i, 0) && !cleanState(i, 0).locked);
    setChecks(new Map(todo.map((i) => [i.path, null])));
    setRound(todo.length ? { done: 0, total: todo.length } : null);
    inBatches(todo, 4, async (i) => { if (live) await check(i); }, (done) => live && setRound(done < todo.length ? { done, total: todo.length } : null));
    return () => { live = false; };
  }, [table.listed]);
  const checkAll = async () => {
    const todo = shown.filter((i) => canCheck(i, 0) && !cleanState(i, 0).locked && checks.get(i.path)?.state !== "safe");
    setRound({ done: 0, total: todo.length, all: true });
    await inBatches(todo, 3, check, (done) => setRound({ done, total: todo.length, all: true }));
    setRound(null);
  };
  const holding = round?.all === true;
  // Changing a filter drops the ticks on rows it hides.
  const changeFilter = (f: CleanFilter) => {
    setFilter(f);
    const keep = new Set(filterClean(items, f).flatMap((i) => [i.path, ...(inside.get(i.path) ?? []).map((c) => c.path)]));
    onTick([...ticked].filter((p) => !keep.has(p)), false);
  };
  const sortBy = (by: CleanSort["by"]) => setSort((s) => (s.by === by ? { by, desc: !s.desc } : { by, desc: by !== "agent" }));
  const head = (by: CleanSort["by"], label: string, cls = "") => (
    <th className={cx("sticky top-0 z-10 bg-ink-900 px-2 py-1.5 font-medium", cls)} aria-sort={sort.by === by ? (sort.desc ? "descending" : "ascending") : "none"}>
      <button type="button" className="inline-flex items-center gap-1 hover:text-fg" onClick={() => sortBy(by)}>
        {label}
        {sort.by === by && (sort.desc ? <ArrowDown className="size-3" /> : <ArrowUp className="size-3" />)}
      </button>
    </th>
  );
  const row = (i: CleanItem, depth: number): React.ReactNode => {
    const sub = inside.get(i.path);
    const checked = checks.get(i.path);
    const on = ticked.has(i.path);
    const status = cleanState(i, depth, checked);
    const ignored = anywayFiles(i, depth, checked);
    const big = notesHighlight(i, depth, notes.over);
    return (
      <Fragment key={i.path}>
        <tr className={cx("border-t border-line align-top max-sm:mx-2 max-sm:my-2 max-sm:block max-sm:rounded-xl max-sm:border max-sm:p-1", big && "bg-warn/[0.06] max-sm:border-warn/30")} data-notes-over={big || undefined}>
          <td className="hidden px-2 py-1.5 text-fg-2 sm:table-cell">{depth === 0 ? name(i.agent) : ""}</td>
          <td className="px-2 py-1.5 max-sm:block">
            <div className="flex items-start gap-2" style={{ paddingLeft: depth * 18 }}>
              <input type="checkbox" className="mt-1 shrink-0" aria-label={`Select ${name(i.agent)} ${i.rel}`} checked={on} disabled={status.locked || busy || !tickable(i, checked)} onChange={(e) => toggle(i.path, e.target.checked)} />
              <span className="min-w-0">
                <span className="flex items-center gap-1">
                  {i.opens && (
                    <button type="button" className="shrink-0 text-fg-3 hover:text-fg" aria-label={sub !== undefined ? `Close ${i.name}` : `Open ${i.name}`} onClick={() => open(i)}>
                      <ChevronRight className={cx("size-4 transition-transform", sub !== undefined && "rotate-90")} />
                    </button>
                  )}
                  <span className="break-words font-mono text-fg">{i.name}</span>
                </span>
                {on && i.warning && !checked && <span className="block text-[11.5px] text-warn">{i.warning}</span>}
                {checked?.state === "safe" && <span className="block text-[11.5px] text-good">{gitCheckText(checked)}</span>}
                {canCheck(i, depth) && checked !== null && (
                  <button type="button" className="text-[11.5px] text-accent hover:underline" onClick={() => check(i)}>
                    {checked ? "Check again" : "Check git"}
                  </button>
                )}
                {ignored.length > 0 && (
                  <button type="button" className="ml-3 text-[11.5px] text-bad hover:underline disabled:opacity-50" disabled={busy} onClick={() => setAnyway({ item: i, files: ignored })}>
                    Delete anyway
                  </button>
                )}
                {i.note && <span className="block text-[11.5px] text-fg-2">{i.note}</span>}
                <span className="block text-[11.5px] text-fg-3 sm:hidden">{depth === 0 && <>{name(i.agent)} · </>}{cleanType(i)} · {relTime(i.changed)}</span>
              </span>
            </div>
          </td>
          <td className="hidden whitespace-nowrap px-2 py-1.5 text-fg-3 sm:table-cell">{cleanType(i)}</td>
          <td className="whitespace-nowrap px-2 py-1.5 text-right tabular-nums max-sm:block max-sm:pl-[2.25rem] max-sm:text-left">{fmtBytes(i.bytes)}</td>
          <td className="hidden whitespace-nowrap px-2 py-1.5 text-fg-3 sm:table-cell">{relTime(i.changed)}</td>
          <td className={cx("px-2 py-1.5 max-sm:block max-sm:pl-[2.25rem]", { warn: "text-warn", neutral: "text-fg-3", good: "text-good" }[statusTone(i, status.locked, checked)])}>
            {checked === null && !status.locked ? <span className="block py-0.5" title={status.text}><Bar w="w-16" /></span> : <Reason status={status} blocked={i.blocked} open={more.has(i.path)} onToggle={() => setMore((m) => { const n = new Set(m); if (!n.delete(i.path)) n.add(i.path); return n; })} />}
            {!status.locked && i.label && <span className="block text-[11.5px] text-fg-3">{i.label}</span>}
          </td>
        </tr>
        {sub === null && [0, 1].map((n) => (
          <tr key={n} className="max-sm:block" aria-busy><td colSpan={6} className="px-2 py-2 max-sm:block" style={{ paddingLeft: (depth + 1) * 18 + 40 }}><Bar w={n ? "w-28" : "w-40"} /></td></tr>
        ))}
        {sub && sub.length === 0 && (
          <tr className="max-sm:block"><td colSpan={6} className="px-2 py-1 text-[12px] text-fg-3 max-sm:block" style={{ paddingLeft: (depth + 1) * 18 + 40 }}>No folders inside.</td></tr>
        )}
        {sub?.map((c) => row(c, depth + 1))}
      </Fragment>
    );
  };
  // An idle agent's leftover processes sit in the table before its first row, and so does the warning of one whose
  // notes/ + scratch/ passed Settings → Disk's.
  const shownAgents = new Set<string>();
  const warnedAgents = new Set<string>();
  const notesWarning = (agent: string): React.ReactNode => {
    const bytes = notes.over.get(agent);
    if (bytes === undefined || warnedAgents.has(agent)) return null;
    warnedAgents.add(agent);
    return (
      <tr key={`notes-${agent}`} className="border-t border-warn/30 bg-warn/10 max-sm:block" role="note">
        <td colSpan={6} className="px-2 py-1.5 text-[12.5px] text-warn max-sm:block">
          <span className="flex items-start gap-2"><TriangleAlert className="mt-0.5 size-3.5 shrink-0" />{notesWarnText(name(agent), bytes, notes.warn)}</span>
        </td>
      </tr>
    );
  };
  // A main clone found safe is deletable, as the API leaves it without `defer`.
  const rows = items.map((i) => afterSafeCheck(i, checks.get(i.path)));
  const shown = filterClean(rows, filter);
  const sorted = sortClean(shown, sort, name);
  const chosen = chosenRows(shown, inside, ticked);
  const total = chosen.reduce((n, i) => n + i.bytes, 0);
  const pickable = selectable(shown, checks);
  const nTicked = pickable.filter((i) => ticked.has(i.path)).length;
  const all = pickable.length > 0 && nTicked === pickable.length;
  useEffect(() => {
    if (allBox.current) allBox.current.indeterminate = nTicked > 0 && !all;
  });
  const processes = (agent: string): React.ReactNode => {
    const ps = left[agent];
    if (shownAgents.has(agent) || !ps?.length || items.find((i) => i.agent === agent)?.blocked === "Working") return null;
    shownAgents.add(agent);
    return (
      <tr key={`ps-${agent}`} className="border-t border-line bg-ink-800/40 max-sm:block">
        <td colSpan={6} className="px-2 py-1.5 text-[12.5px] max-sm:block">
         <div className="w-0 min-w-full space-y-1">
          <div className="flex items-center gap-3">
            <span className="min-w-0 flex-1 text-fg-2">
              {name(agent)}: {ps.length} process{ps.length === 1 ? "" : "es"} still running
            </span>
            <ActionButton type="button" variant="secondary" className="shrink-0 px-2.5 py-1 text-[12px]" pending={stop.busy && stop.agent === agent} pendingLabel="Stopping…" disabled={stop.busy || busy} onClick={() => onStop(agent)}>
              Stop them
            </ActionButton>
          </div>
          {stop.agent === agent && <ErrorLine error={stop.error} />}
          <ul className="space-y-0.5 text-fg-3">
            {ps.map((p) => (
              <li key={p.pid} className="flex gap-3">
                <span className="min-w-0 flex-1 truncate font-mono" title={p.command}>{p.command}</span>
                <span className="shrink-0 tabular-nums">{fmtDuration(p.age_secs * 1000)}</span>
              </li>
            ))}
          </ul>
         </div>
        </td>
      </tr>
    );
  };
  const agents = [...new Set(items.map((i) => i.agent))];
  const types = [...new Set(items.map(cleanType))];
  return (
    <div className="flex min-h-0 flex-1 flex-col gap-2">
      {err && <Callout tone="bad" icon={<TriangleAlert />}>{err}</Callout>}
      {items.length === 0 ? (
        <p className="text-[13px] text-fg-3">Nothing in any workspace.</p>
      ) : (
        <>
        <div className="flex flex-wrap items-center gap-2 text-[12.5px] text-fg-2">
          <select className="input min-w-0 flex-1 sm:w-48 sm:flex-none" aria-label="Agent" disabled={holding} value={filter.agent} onChange={(e) => changeFilter({ ...filter, agent: e.target.value })}>
            <option value="">All agents</option>
            {agents.map((a) => <option key={a} value={cleanFilterAgent(a)}>{name(a)}</option>)}
          </select>
          <select className="input min-w-0 flex-1 sm:w-48 sm:flex-none" aria-label="Type" disabled={holding} value={filter.type} onChange={(e) => changeFilter({ ...filter, type: e.target.value })}>
            <option value="">All types</option>
            {types.map((x) => <option key={x} value={x}>{x}</option>)}
          </select>
          <label className="flex w-full items-center gap-1.5 sm:w-auto">
            <input type="checkbox" disabled={holding} checked={filter.deletable} onChange={(e) => changeFilter({ ...filter, deletable: e.target.checked })} />
            Deletable only
          </label>
          <label className="flex items-center gap-1.5">
            <input ref={allBox} type="checkbox" aria-label="Select all shown" checked={all} disabled={busy || pickable.length === 0} onChange={(e) => onTick(pickable.map((i) => i.path), e.target.checked)} />
            Select all
          </label>
          {/* One round at a time: Check git on all waits for the first round, so the status line counts one. */}
          <button type="button" className="btn px-2.5 py-1 text-[12px]" disabled={busy || round !== null || !shown.some((i) => canCheck(i, 0) && !cleanState(i, 0).locked)} onClick={checkAll}>
            Check git on all
          </button>
          <label className="flex w-full items-center gap-2 sm:hidden">
            Sort by
            <select className="input flex-1" aria-label="Sort by" value={sort.by} onChange={(e) => setSort({ by: e.target.value as CleanSort["by"], desc: e.target.value !== "agent" })}>
              <option value="size">Size</option>
              <option value="agent">Agent</option>
              <option value="changed">Last change</option>
            </select>
          </label>
        </div>
        <div className="min-h-0 flex-1 overflow-auto rounded-xl border border-line">
          <table className="w-full text-left text-[12.5px] sm:min-w-[640px] max-sm:block">
            <thead className="text-[11.5px] uppercase tracking-wide text-fg-3 max-sm:hidden">
              <tr>
                {head("agent", "Agent", "hidden sm:table-cell")}
                <th className="sticky top-0 z-10 bg-ink-900 px-2 py-1.5 font-medium">Item</th>
                <th className="sticky top-0 z-10 hidden bg-ink-900 px-2 py-1.5 font-medium sm:table-cell">Type</th>
                {head("size", "Size", "text-right")}
                {head("changed", "Last change", "hidden sm:table-cell")}
                <th className="sticky top-0 z-10 bg-ink-900 px-2 py-1.5 font-medium">Status</th>
              </tr>
            </thead>
            <tbody className="max-sm:block">
              {sorted.map((i) => (
                <Fragment key={i.path}>
                  {notesWarning(i.agent)}
                  {processes(i.agent)}
                  {row(i, 0)}
                </Fragment>
              ))}
              {sorted.length === 0 && <tr className="max-sm:block"><td colSpan={6} className="px-3 py-4 text-[13px] text-fg-3 max-sm:block">Nothing matches these filters.</td></tr>}
            </tbody>
          </table>
        </div>
        </>
      )}
      {items.length > 0 && <p className="text-[12px] text-fg-3">{EQUIVALENT}</p>}
      {anyway && (
        <ConfirmDialog
          title={`Delete ${anyway.item.name} anyway?`}
          danger
          confirmLabel="Delete anyway"
          body={
            <>
              <p>Nothing in it is unpushed, uncommitted or stashed, but these ignored files aren't build output and go with it:</p>
              <ul className="mt-2 max-h-48 space-y-0.5 overflow-auto rounded-lg border border-line p-2 font-mono text-[12px] text-fg">
                {anyway.files.map((f) => <li key={f} className="break-all">{f}</li>)}
              </ul>
            </>
          }
          onClose={() => setAnyway(null)}
          onConfirm={() => {
            const { item, files } = anyway;
            setAnyway(null);
            onConfirm([item.path], [{ path: item.path, ignored: files }]);
          }}
        />
      )}
      {asking && chosen.length > 0 && (
        <ConfirmDialog
          title={`Delete ${chosen.length === 1 ? chosen[0].name : `${chosen.length} items`}?`}
          danger
          confirmLabel="Delete"
          body={<p>This frees {fmtBytes(total)} and can't be undone.</p>}
          onClose={() => setAsking(false)}
          onConfirm={() => {
            setAsking(false);
            onConfirm(chosen.map((i) => i.path));
          }}
        />
      )}
      <div className="flex shrink-0 flex-wrap items-center justify-end gap-2 border-t border-line pt-2">
        <span className="w-full min-w-0 text-[13px] text-fg-2 sm:w-auto sm:flex-1">
          {chosen.length === 0 ? "Nothing selected" : `${chosen.length} selected · ${fmtBytes(total)}`}
        </span>
        <CopyCommands items={chosen} name={name} />
        <button className="btn-primary" disabled={chosen.length === 0 || busy} onClick={() => setAsking(true)}>
          Delete selected
        </button>
      </div>
    </div>
  );
}

/** A status: a long locked reason shows its first line and how many more, the full list on expand. */
function Reason({ status, blocked, open, onToggle }: { status: { text: string; locked: boolean }; blocked: string; open: boolean; onToggle: () => void }) {
  const lines = status.locked && blocked ? reasonLines(blocked) : [];
  if (lines.length < 2 && status.text.length <= 60) return <>{status.text}</>;
  const all = lines.length > 1 ? lines : [blocked || status.text];
  return (
    <>
      {open ? (
        <ul className="list-disc space-y-0.5 pl-4">{all.map((l, n) => <li key={n} className="break-words">{l}</li>)}</ul>
      ) : (
        <span className="block max-w-[34ch] truncate" title={status.text}>
          {all[0].startsWith("❔") ? "" : status.text.startsWith("❔") ? "❔ " : status.locked && !all[0].startsWith("Locked") ? "Locked: " : ""}{all[0]}
        </span>
      )}
      <button type="button" className="text-[11.5px] text-accent hover:underline" aria-expanded={open} onClick={onToggle}>
        {open ? "Show less" : all.length > 1 ? `Show all ${all.length}` : "Show all"}
      </button>
    </>
  );
}

