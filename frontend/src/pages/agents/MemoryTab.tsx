import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Link } from "react-router";
import { ChevronRight, Download, History, Pencil, Pin, PinOff, Plus, RotateCcw, Search, Trash2, Upload, Users, X } from "lucide-react";
import { api, MEMORY_TYPES, type Agent, type Memory, type MemoryType } from "../../lib/api";
import { useServerEvents, type ServerEvent } from "../../lib/events";
import { cx } from "../../lib/format";
import { relTime } from "../../lib/time";
import { ActionButton } from "../../components/ActionButton";
import { ErrorLine } from "../../components/Callout";
import { Tip } from "../../components/HoverTip";
import { errorText, useAction } from "../../lib/useAction";

/** What each type means, in the picker and on hover. */
const TYPE_INFO: Record<MemoryType, { label: string; hint: string }> = {
  user: { label: "User", hint: "Who you are and what you prefer. Always in its prompt." },
  feedback: { label: "Feedback", hint: "How you want it to work: corrections and approaches you confirmed. Always in its prompt." },
  project: { label: "Project", hint: "Facts and decisions about the work. They age: the ones it used lately come first." },
  reference: { label: "Reference", hint: "Where things live: URLs, paths, dashboards." },
  episode: { label: "Episode", hint: "What happened in one run." },
  procedure: { label: "Procedure", hint: "A way of doing something that worked." },
};

const UNTRUSTED = new Set(["web", "email", "github"]);
/** A memory row's action: a small icon, in a 44px slot on a phone (width < 48rem, the `hit-44` rule). */
const ACT = "inline-flex items-center justify-center max-md:size-11";

/** Where a memory came from, in words. */
function sourceText(m: Memory, agent: Agent): string {
  // A team memory whose agent was deleted has no `by`: it was never the viewing agent's.
  const who = m.own === false ? (m.by ?? "a former agent") : agent.name;
  switch (m.source) {
    case "user": return "You added it";
    case "agent_run": return `${who} learned it in a run`;
    case "web": return "Read on the web: unverified";
    case "email": return "From an email: unverified";
    case "github": return "Read on GitHub: unverified";
    case "agent": return "Another agent told it";
    case "dream": return "Consolidated from other memories";
    case "import": return "Imported";
    default: return `Saved by ${who}`;
  }
}

/** How an ended memory ended, in words. */
function endText(m: Memory): string {
  if (m.version_of != null) return `Earlier version · ${m.end_reason || "updated"}`;
  if (m.end_reason === "merged") return `Merged into #${m.superseded_by}`;
  if (m.end_reason === "contradicted") return `Replaced by #${m.superseded_by}: a newer fact`;
  return m.end_reason ? m.end_reason[0].toUpperCase() + m.end_reason.slice(1) : "Forgotten";
}

function TypeChip({ type }: { type: Memory["type"] }) {
  if (!type) return <span className="chip py-0 text-[10px] text-fg-3">untyped</span>;
  const t = TYPE_INFO[type];
  return (
    <Tip name={t.hint}>
      <span className="chip py-0 text-[10px]">{t.label.toLowerCase()}</span>
    </Tip>
  );
}

function TypeSelect({ value, onChange, className }: { value: MemoryType; onChange: (t: MemoryType) => void; className?: string }) {
  return (
    <select className={cx("input py-1.5", className)} value={value} onChange={(e) => onChange(e.target.value as MemoryType)} title={TYPE_INFO[value].hint}>
      {MEMORY_TYPES.map((t) => <option key={t} value={t}>{TYPE_INFO[t].label}</option>)}
    </select>
  );
}

/** Pinned first, then the user's own facts and feedback, then the rest; newest first within each. */
function ordered(ms: Memory[]): Memory[] {
  const rank = (m: Memory) => (m.pinned ? 0 : m.type === "user" || m.type === "feedback" ? 1 : 2);
  const saved = (m: Memory) => m.updated_at ?? m.created_at;
  return [...ms].sort((a, b) => rank(a) - rank(b) || saved(b).localeCompare(saved(a)) || b.id - a.id);
}

/**
 * The Memory tab: what the agent knows, by type, with where each fact came from and its history. Search goes by
 * meaning as well as words, like the agent's own recall. Nothing here is ever lost: forgetting, editing and the
 * agent's own tidying keep the old text, which History and Forgotten bring back.
 */
export function MemoryTab({ agent }: { agent: Agent }) {
  const [mems, setMems] = useState<Memory[] | null>(null);
  const [q, setQ] = useState("");
  const [found, setFound] = useState<Memory[] | null>(null);
  const [filter, setFilter] = useState<MemoryType | "all">("all");
  const [ended, setEnded] = useState<Memory[] | null>(null);
  const [showEnded, setShowEnded] = useState(false);
  const [byMeaning, setByMeaning] = useState(false);
  const [failed, setFailed] = useState<string | null>(null);
  const [endedFailed, setEndedFailed] = useState<string | null>(null);
  const load = useCallback(() => {
    setFailed(null);
    api.memories(agent.id).then(setMems).catch((e) => setFailed(`Couldn't load the memories: ${errorText(e)}`));
    if (showEnded) {
      setEndedFailed(null);
      api.endedMemories(agent.id).then(setEnded).catch((e) => setEndedFailed(`Couldn't load the forgotten memories: ${errorText(e)}`));
    }
  }, [agent.id, showEnded]);
  useEffect(load, [load]);
  useEffect(() => { api.memoryStatus().then((s) => setByMeaning(s.embeddings === "ready")).catch(() => {}); }, []);
  // Searching asks Loft, which ranks by meaning and words; typing waits a moment before it asks.
  const query = q.trim();
  const searchSeq = useRef(0);
  const runSearch = useCallback(() => {
    if (!query) { setFound(null); return; }
    const n = ++searchSeq.current;
    api.memories(agent.id, query).then((r) => { if (n === searchSeq.current) setFound(r); }).catch(() => {});
  }, [agent.id, query]);
  useEffect(() => {
    const t = setTimeout(runSearch, 220);
    return () => clearTimeout(t);
  }, [runSearch]);
  useServerEvents(useCallback((e: ServerEvent) => {
    if (e.type === "memory" && e.agent_id === agent.id) { load(); runSearch(); }
  }, [agent.id, load, runSearch]));

  const counts = useMemo(() => {
    const c = new Map<string, number>();
    for (const m of mems ?? []) c.set(m.type, (c.get(m.type) ?? 0) + 1);
    return c;
  }, [mems]);
  const source = query ? found : mems && ordered(mems);
  const visible = (source ?? []).filter((m) => filter === "all" || m.type === filter);
  const team = !agent.shared_by && agent.group?.trim() ? agent.group.trim() : "";

  return (
    <div className="space-y-4 p-5">
      <p className="text-[12.5px] leading-relaxed text-fg-2">
        {agent.shared_by
          ? <>Long-term memory is shared: everyone in your org who uses {agent.name} reads and writes these. Never save a key or password here. </>
          : <>What {agent.name} knows across sessions{team ? <>, with what its team <span className="text-fg">{team}</span> shares</> : null}. </>}
        Its prompt holds your facts, your feedback and pinned memories; the rest come up when a message is about them.
      </p>
      <AddMemory agent={agent} team={team} />
      <div className="space-y-2">
        <div className="relative">
          <Search className="pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-fg-3" />
          <input className="input py-1.5 pr-7 pl-8" placeholder={byMeaning ? "Search by meaning or words" : "Search memories"} value={q} onChange={(e) => setQ(e.target.value)} aria-label="Search memories" />
          {q && (
            <button className="absolute top-1/2 right-2 -translate-y-1/2 text-fg-3 hover:text-fg" onClick={() => setQ("")} aria-label="Clear search">
              <X className="size-3.5" />
            </button>
          )}
        </div>
        {(mems?.length ?? 0) > 0 && (
          <div className="flex flex-wrap gap-1" role="tablist" aria-label="Filter by type">
            {(["all", ...MEMORY_TYPES] as const).filter((t) => t === "all" || counts.get(t)).map((t) => (
              <button
                key={t}
                role="tab"
                aria-selected={filter === t}
                onClick={() => setFilter(t)}
                className={cx("rounded-full px-2 py-0.5 text-[11.5px] transition", filter === t ? "bg-white/[0.08] text-fg" : "text-fg-3 hover:text-fg")}
              >
                {t === "all" ? "All" : TYPE_INFO[t].label} <span className="font-mono text-[10.5px] text-fg-3">{t === "all" ? mems?.length : counts.get(t)}</span>
              </button>
            ))}
            {!!counts.get("") && filter === "all" && <span className="px-1 py-0.5 text-[11px] text-fg-3">· {counts.get("")} untyped</span>}
          </div>
        )}
      </div>
      {!mems && (failed ? <ErrorLine error={failed} onRetry={load} /> : <div className="skeleton h-24 rounded-xl" />)}
      {mems?.length === 0 && <div className="py-6 text-center text-[12.5px] text-fg-3">Nothing remembered yet.</div>}
      {query && found?.length === 0 && <div className="py-4 text-center text-[12.5px] text-fg-3">No memory is about that.</div>}
      <ul className="space-y-2">
        {visible.map((m) => <MemoryRow key={m.id} agent={agent} m={m} />)}
      </ul>
      <div className="space-y-2 border-t border-line pt-3">
        <div className="flex flex-wrap items-center gap-x-3 gap-y-1.5 text-[12px]">
          <button className="inline-flex items-center gap-1 text-fg-3 hover:text-fg" aria-expanded={showEnded} onClick={() => setShowEnded((s) => !s)}>
            <ChevronRight className={cx("size-3.5 transition", showEnded && "rotate-90")} /> Forgotten and replaced
          </button>
          <span className="ml-auto" />
          <ExportImport agent={agent} />
        </div>
        {showEnded && (
          <ul className="space-y-1.5">
            {/* A failed reload says so above the list it couldn't refresh. */}
            {endedFailed ? <li><ErrorLine error={endedFailed} onRetry={load} /></li> : !ended && <div className="skeleton h-10 rounded-xl" />}
            {ended?.length === 0 && <li className="py-2 text-[12px] text-fg-3">Nothing forgotten.</li>}
            {ended?.map((m) => <EndedRow key={m.id} agent={agent} m={m} />)}
          </ul>
        )}
      </div>
    </div>
  );
}

function AddMemory({ agent, team }: { agent: Agent; team: string }) {
  const [title, setTitle] = useState("");
  const [body, setBody] = useState("");
  const [type, setType] = useState<MemoryType>("user");
  const [shared, setShared] = useState(false);
  const add = useAction();
  const submit = () => add.run(async () => {
    await api.addMemory(agent.id, title, body, { type, scope: shared ? "team" : "agent" });
    setTitle(""); setBody(""); setShared(false);
  });
  return (
    <form className="space-y-2" onSubmit={(e) => { e.preventDefault(); if (title.trim()) submit(); }}>
      <div className="flex gap-2">
        <input className="input" placeholder="Teach it something: a one-line title" value={title} onChange={(e) => setTitle(e.target.value)} />
        <ActionButton variant="secondary" className="shrink-0" type="submit" icon={<Plus className="size-3.5" />} pending={add.busy} disabled={!title.trim()} aria-label={add.busy ? "Adding memory…" : "Add memory"} />
      </div>
      <ErrorLine error={add.error} />
      {title.trim() && (
        <>
          <textarea className="input min-h-[64px] resize-y" placeholder="Details (optional)" value={body} onChange={(e) => setBody(e.target.value)} />
          <div className="flex items-center gap-3">
            <TypeSelect value={type} onChange={setType} className="w-auto" />
            {team && (
              <label className="flex items-center gap-1.5 text-[12px] text-fg-2">
                <input type="checkbox" checked={shared} onChange={(e) => setShared(e.target.checked)} /> Share with {team}
              </label>
            )}
          </div>
          <p className="text-[11.5px] text-fg-3">{TYPE_INFO[type].hint}</p>
        </>
      )}
    </form>
  );
}

function MemoryRow({ agent, m }: { agent: Agent; m: Memory }) {
  const [open, setOpen] = useState(false);
  const [editing, setEditing] = useState(false);
  const [history, setHistory] = useState<Memory[] | null>(null);
  const [showHistory, setShowHistory] = useState(false);
  const act = useAction();
  const forget = useAction();
  const untrusted = UNTRUSTED.has(m.source);
  // A reloaded memory (a new version) has a new history.
  useEffect(() => { if (showHistory) api.memoryHistory(agent.id, m.id).then(setHistory).catch(() => setHistory([])); }, [showHistory, agent.id, m.id, m.updated_at]);
  return (
    <li className={cx("group rounded-xl border bg-ink-850/60 px-3 py-2.5", m.pinned ? "border-accent/25" : "border-line", m.stale && "opacity-70")}>
      {editing ? (
        <EditMemory agent={agent} m={m} onDone={() => setEditing(false)} />
      ) : (
        <>
          <button
            className="flex w-full items-start gap-1.5 text-left text-[13px] leading-snug"
            aria-expanded={open}
            onClick={() => setOpen((o) => !o)}
          >
            <ChevronRight className={cx("mt-0.5 size-3.5 shrink-0 text-fg-3 transition", open && "rotate-90")} />
            <span className="min-w-0 flex-1 break-words">{m.title}</span>
            {m.pinned && <Pin className="mt-0.5 size-3 shrink-0 text-accent" aria-label="Pinned" />}
          </button>
          {open && (
            <div className="mt-1.5 space-y-2 pl-5">
              <div className="whitespace-pre-wrap break-words text-[12.5px] leading-relaxed text-fg-2">{m.content}</div>
              <div className={cx("text-[11.5px]", untrusted ? "text-warn" : "text-fg-3")}>
                {m.source_msg ? (
                  <Link className="hover:text-fg hover:underline" to={`/agents/${encodeURIComponent(m.agent_id)}#msg-${m.source_msg}`}>
                    {sourceText(m, agent)} →
                  </Link>
                ) : sourceText(m, agent)}
                {m.use_count > 0 && <span className="text-fg-3"> · used {m.use_count}×{m.last_used_at ? `, last ${relTime(m.last_used_at)}` : ""}</span>}
              </div>
            </div>
          )}
          {/* On a phone the 44px actions hang 10px past their line, into the gap above (hence mt-2.5) and the card's padding
              below, so the card grows by as little as they allow and they cover no other control. */}
          <div className="mt-1.5 flex flex-wrap items-center gap-1.5 pl-5 font-mono text-[10.5px] text-fg-3 max-md:mt-2.5">
            <TypeChip type={m.type} />
            {m.scope === "team" && (
              <Tip name={m.own === false && m.by ? `Shared by ${m.by} with ${m.team}` : `Shared with ${m.team}`}>
                <span className="chip py-0 text-[10px]"><Users className="size-2.5" />{m.team}</span>
              </Tip>
            )}
            {m.stale && <Tip name="Unused for months: it stays, but leaves the prompt's index."><span className="chip py-0 text-[10px]">unused</span></Tip>}
            <span>#{m.id}</span>
            <span>{relTime(m.updated_at ?? m.created_at)}</span>
            {m.tags && m.tags.split(",").map((t) => <span key={t} className="chip py-0 text-[10px]">{t.trim()}</span>)}
            <span className={cx("ml-auto flex items-center gap-2 transition group-hover:opacity-100 focus-within:opacity-100 max-md:-my-2.5 max-md:gap-0 max-md:opacity-100", open || act.busy || act.error || forget.busy || forget.error ? "opacity-100" : "opacity-0")}>
              <Tip name={m.pinned ? "Unpin" : untrusted ? "Unverified: can't be pinned" : "Pin: always in its prompt"}>
                <ActionButton
                  variant="bare"
                  className={cx(ACT, "hover:text-fg disabled:opacity-40")}
                  icon={m.pinned ? <PinOff className="size-3.5" /> : <Pin className="size-3.5" />}
                  disabled={act.busy || forget.busy || (untrusted && !m.pinned)}
                  onClick={() => act.run(() => api.editMemory(agent.id, m.id, { pinned: !m.pinned }))}
                  aria-label={m.pinned ? "Unpin" : "Pin"}
                />
              </Tip>
              <Tip name="Edit">
                <button className={cx(ACT, "hover:text-fg")} onClick={() => { setEditing(true); setOpen(true); }} aria-label="Edit"><Pencil className="size-3.5" /></button>
              </Tip>
              <Tip name="History">
                <button className={cx(ACT, "hover:text-fg", showHistory && "text-fg")} onClick={() => { setShowHistory((s) => !s); setOpen(true); }} aria-label="History" aria-expanded={showHistory}><History className="size-3.5" /></button>
              </Tip>
              <Tip name="Forget (you can bring it back)">
                <ActionButton
                  variant="bare"
                  className={cx(ACT, "hover:text-bad")}
                  icon={<Trash2 className="size-3.5" />}
                  pending={forget.busy}
                  disabled={act.busy}
                  onClick={() => forget.run(() => api.deleteMemory(agent.id, m.id))}
                  aria-label={forget.busy ? "Forgetting…" : "Forget"}
                />
              </Tip>
            </span>
          </div>
          {/* Past the actions' 10px hang on a phone, so they cover neither the error nor the first version's Restore. */}
          <ErrorLine error={act.error ?? forget.error} className="mt-1.5 pl-5 max-md:mt-2.5" />
          {showHistory && (
            <div className="mt-2 space-y-1.5 border-l border-line pl-3 ml-5 max-md:mt-2.5">
              {!history && <div className="skeleton h-8 rounded-lg" />}
              {history?.length === 0 && <div className="text-[11.5px] text-fg-3">No earlier versions.</div>}
              {history?.map((h) => <EndedRow key={h.id} agent={agent} m={h} compact />)}
            </div>
          )}
        </>
      )}
    </li>
  );
}

function EditMemory({ agent, m, onDone }: { agent: Agent; m: Memory; onDone: () => void }) {
  const [title, setTitle] = useState(m.title);
  const [content, setContent] = useState(m.content);
  const [type, setType] = useState<MemoryType>(m.type || "project");
  const save = useAction();
  const changed = title.trim() !== m.title || content.trim() !== m.content || type !== m.type;
  return (
    <form
      className="space-y-2"
      onSubmit={(e) => {
        e.preventDefault();
        save.run(async () => {
          await api.editMemory(agent.id, m.id, { title: title.trim(), content: content.trim(), type });
          onDone();
        });
      }}
    >
      <input className="input py-1.5" value={title} onChange={(e) => setTitle(e.target.value)} aria-label="Title" autoFocus />
      <textarea className="input min-h-[80px] resize-y" value={content} onChange={(e) => setContent(e.target.value)} aria-label="Body" />
      <div className="flex items-center gap-2">
        <TypeSelect value={type} onChange={setType} className="w-auto" />
        <span className="ml-auto" />
        <button type="button" className="btn-ghost" onClick={onDone}>Cancel</button>
        <ActionButton variant="secondary" type="submit" pending={save.busy} pendingLabel="Saving…" disabled={!changed || !title.trim() || !content.trim()}>Save</ActionButton>
      </div>
      <p className="text-[11.5px] text-fg-3">The current text stays in its history.</p>
      <ErrorLine error={save.error} />
    </form>
  );
}

/** A memory that ended (forgotten, merged, replaced) or an earlier version, with a way back. */
function EndedRow({ agent, m, compact }: { agent: Agent; m: Memory; compact?: boolean }) {
  const [open, setOpen] = useState(false);
  const restore = useAction();
  return (
    <li className={cx("list-none", !compact && "rounded-xl border border-line bg-ink-900/60 px-3 py-2")}>
      <div className="flex items-start gap-2">
        <button className="min-w-0 flex-1 text-left" aria-expanded={open} onClick={() => setOpen((o) => !o)}>
          <div className={cx("break-words leading-snug", compact ? "text-[12px] text-fg-2" : "text-[12.5px] text-fg-2")}>{m.title}</div>
          <div className="font-mono text-[10.5px] text-fg-3">{endText(m)} · {relTime(m.valid_to ?? m.updated_at ?? m.created_at)}</div>
        </button>
        <Tip name={m.version_of != null ? "Make this the text again" : "Bring it back"} left>
          <ActionButton
            variant="bare"
            className="mt-0.5 text-fg-3 hover:text-fg"
            icon={<RotateCcw className="size-3.5" />}
            pending={restore.busy}
            onClick={() => restore.run(() => api.restoreMemory(agent.id, m.id))}
            aria-label={m.version_of != null ? "Restore this version" : "Restore"}
          />
        </Tip>
      </div>
      {open && <div className="mt-1 whitespace-pre-wrap break-words text-[12px] leading-relaxed text-fg-3">{m.content}</div>}
      <ErrorLine error={restore.error} className="mt-1" />
    </li>
  );
}

/** Memories as a Markdown file, readable outside Loft, and back. */
function ExportImport({ agent }: { agent: Agent }) {
  const file = useRef<HTMLInputElement>(null);
  const act = useAction();
  const [note, setNote] = useState<string | null>(null);
  const exportNow = () => act.run(async () => {
    const { markdown } = await api.exportMemories(agent.id);
    const url = URL.createObjectURL(new Blob([markdown], { type: "text/markdown" }));
    const a = document.createElement("a");
    a.href = url;
    a.download = `${agent.name.replace(/[^\w.-]+/g, "-")}-memories.md`;
    a.click();
    URL.revokeObjectURL(url);
  });
  const importFile = (f: File) => act.run(async () => {
    const { imported } = await api.importMemories(agent.id, await f.text());
    setNote(imported ? `Imported ${imported} ${imported === 1 ? "memory" : "memories"}.` : "Nothing new to import.");
  });
  return (
    <>
      <button className="inline-flex items-center gap-1 text-fg-3 hover:text-fg disabled:opacity-50" disabled={act.busy} onClick={exportNow}>
        <Download className="size-3.5" /> Export
      </button>
      <button className="inline-flex items-center gap-1 text-fg-3 hover:text-fg disabled:opacity-50" disabled={act.busy} onClick={() => file.current?.click()}>
        <Upload className="size-3.5" /> Import
      </button>
      <input ref={file} type="file" accept=".md,text/markdown,text/plain" className="hidden" onChange={(e) => { const f = e.target.files?.[0]; if (f) importFile(f); e.target.value = ""; }} />
      {note && <span className="w-full text-right text-[11.5px] text-fg-3">{note}</span>}
      {act.error && <ErrorLine error={act.error} className="w-full" />}
    </>
  );
}
