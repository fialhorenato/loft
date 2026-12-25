import { useCallback, useEffect, useMemo, useState } from "react";
import { AlarmClock, AlertTriangle, Bot, Check, ChevronRight, Clock, Eye, Loader2, Moon, RefreshCw, Save, ScanSearch, ShieldCheck, Trash2, X, Zap } from "lucide-react";
import { api, type Agent, type Beat, type Probe } from "../../lib/api";
import { useServerEvents, type ServerEvent } from "../../lib/events";
import { cx, fmtInterval } from "../../lib/format";
import { fmtClock, fmtDayTime, nextRunText, relTime } from "../../lib/time";
import { ActionButton } from "../../components/ActionButton";
import { ErrorLine } from "../../components/Callout";
import { errorText, useAction } from "../../lib/useAction";
import { approvalNote } from "../../lib/permission";
import { QuietHours } from "./QuietHours";
import { INTERVALS } from "./Inspector";

type Draft = Pick<Agent, "interval_minutes" | "quiet_hours">;
const draftOf = (a: Agent): Draft => ({ interval_minutes: a.interval_minutes, quiet_hours: a.quiet_hours ?? [] });
const probesOf = (a: Agent): Probe[] => a.heartbeat?.probes ?? [];
const plural = (n: number, w: string) => `${n} ${w}${n === 1 ? "" : "s"}`;

/** The Autonomy tab: when the agent wakes on its own, what it watches, and what its heartbeat did. */
export function AutonomyTab({ agent }: { agent: Agent }) {
  const initial = useMemo(() => draftOf(agent), [agent]);
  const [draft, setDraft] = useState<Draft>(initial);
  const dirty = JSON.stringify(initial) !== JSON.stringify(draft);
  // Follow saves from elsewhere (another browser, a chat command) while nothing is edited here.
  const [base, setBase] = useState(initial);
  useEffect(() => {
    if (JSON.stringify(base) !== JSON.stringify(initial)) {
      if (JSON.stringify(draft) === JSON.stringify(base)) setDraft(initial);
      setBase(initial);
    }
  }, [initial, base, draft]);
  const saving = useAction();
  const save = () => saving.run(() => api.updateAgent(agent.id, draft));

  const [beats, setBeats] = useState<Beat[] | null>(null);
  const [failed, setFailed] = useState<string | null>(null);
  const load = useCallback(() => {
    setFailed(null);
    api.heartbeats(agent.id).then((r) => setBeats(r.beats)).catch((e) => setFailed(`Couldn't load the heartbeat's activity: ${errorText(e)}`));
  }, [agent.id]);
  useEffect(load, [load]);
  useServerEvents(useCallback((e: ServerEvent) => { if (e.type === "heartbeat" && e.agent_id === agent.id) load(); }, [agent.id, load]));

  return (
    <div className="space-y-7 p-5">
      <Overview agent={agent} beats={beats} />
      <Upcoming agent={agent} />
      <Probes agent={agent} />
      <AllowedCommands agent={agent} />
      <Cadence agent={agent} draft={draft} set={(k, v) => setDraft((d) => ({ ...d, [k]: v }))} />
      {(dirty || saving.error) && (
        <div className="sticky bottom-0 -mx-5 flex flex-wrap items-center gap-2 border-t border-line bg-ink-900/95 px-5 py-3 backdrop-blur">
          <ActionButton icon={<Save className="size-3.5" />} pending={saving.busy} pendingLabel="Saving…" disabled={!dirty} onClick={save}>
            Save changes
          </ActionButton>
          {dirty && <button className="btn-ghost" onClick={() => setDraft(initial)}>Discard</button>}
          <ErrorLine error={saving.error} className="min-w-0 basis-full break-words" />
        </div>
      )}
      <Activity beats={beats} failed={failed} onRetry={load} agent={agent} />
    </div>
  );
}

function Section({ title, hint, icon, action, children }: { title: string; hint?: React.ReactNode; icon: React.ReactNode; action?: React.ReactNode; children: React.ReactNode }) {
  return (
    <section className="space-y-2.5">
      <div className="flex items-center gap-2">
        <span className="text-fg-3">{icon}</span>
        <span className="eyebrow flex-1">{title}</span>
        {action}
      </div>
      {hint && <p className="text-[11.5px] leading-snug text-fg-3">{hint}</p>}
      {children}
    </section>
  );
}

/** A small on/off switch for a row. Turning something off keeps it: turning it back on restores it as it was. */
function Switch({ on, busy, label, onChange }: { on: boolean; busy?: boolean; label: string; onChange: (on: boolean) => void }) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={on}
      aria-label={label}
      title={on ? `Turn off: ${label}` : `Turn on: ${label}`}
      disabled={busy}
      onClick={() => onChange(!on)}
      className={cx("mt-0.5 flex h-[18px] w-8 shrink-0 items-center rounded-full p-0.5 transition-colors disabled:opacity-60", on ? "bg-accent" : "bg-ink-700")}
    >
      <span className={cx("size-3.5 rounded-full bg-ink-950 transition-transform", on && "translate-x-3.5")} />
    </button>
  );
}

function Stat({ label, value }: { label: string; value: string }) {
  return (
    <div className="min-w-0 rounded-xl border border-line bg-ink-850/60 px-3 py-2">
      <div className="break-words font-mono text-[15px] leading-tight text-fg">{value}</div>
      <div className="text-[11px] leading-tight text-fg-3">{label}</div>
    </div>
  );
}

/** What the heartbeat does, and how it went over the last day. */
function Overview({ agent, beats }: { agent: Agent; beats: Beat[] | null }) {
  const day = (beats ?? []).filter((b) => Date.now() - new Date(b.at).getTime() < 86_400_000);
  const woke = day.filter((b) => b.outcome !== "skipped").length;
  const acks = agent.acks_in_row ?? 0;
  return (
    <div className="space-y-3">
      <div className="grid grid-cols-3 gap-2">
        <Stat label="checks in 24h" value={beats ? String(day.length) : "…"} />
        <Stat label="model wakes" value={beats ? String(woke) : "…"} />
        <Stat label="last acted" value={agent.last_acted_at ? relTime(agent.last_acted_at) : "—"} />
      </div>
      {acks >= 5 && <p className="text-[11.5px] text-warn">{acks} wakes in a row with nothing to do. If it should be doing something, check its standing instructions.</p>}
    </div>
  );
}

type Item = { key: string; at: string; title: string; sub: string; note?: string | null; icon: React.ReactNode; on?: boolean; toggle?: (on: boolean) => Promise<unknown>; cancel?: () => Promise<unknown> };

/** Everything that will wake it, soonest first: the next heartbeat check, its own wakes, /loop and /schedule. */
function Upcoming({ agent }: { agent: Agent }) {
  const act = useAction();
  const [which, setWhich] = useState<string | null>(null);
  const probes = probesOf(agent).filter((p) => p.enabled).length;
  const ownWakes = (agent.wakes ?? []).filter((w) => w.enabled !== false).length;
  const items: Item[] = [];
  if (agent.interval_minutes > 0 && agent.next_run_at) {
    items.push({
      key: "hb",
      at: agent.next_run_at,
      title: "Heartbeat check",
      sub: probes ? `Runs ${plural(probes, "probe")}; wakes it only on a change` : ownWakes ? "Skipped while it has its own wake set" : "Wakes it",
      icon: <Bot className="size-3.5" />,
    });
  }
  for (const w of agent.wakes ?? []) {
    const note = w.watch ? approvalNote(w) : null;
    items.push({
      key: w.id,
      at: w.at,
      title: w.reason,
      sub: (w.watch ? `Set by ${agent.name} · sooner if \`${w.watch}\` changes` : `Set by ${agent.name}`) + (agent.interval_minutes > 0 ? "" : " · held while the heartbeat is off"),
      note: note && `watch ${note}`,
      icon: w.watch ? <Eye className="size-3.5" /> : <AlarmClock className="size-3.5" />,
      on: w.enabled !== false,
      toggle: (v) => api.wakeToggle(agent.id, w.id, v),
    });
  }
  if (agent.loop) {
    items.push({ key: "loop", at: agent.loop.next_at, title: agent.loop.prompt, sub: `Your /loop ${fmtInterval(agent.loop.interval_minutes)}`, icon: <RefreshCw className="size-3.5" />, cancel: () => api.loopStop(agent.id) });
  }
  for (const s of agent.schedules ?? []) {
    items.push({ key: s.id, at: s.next_at, title: s.prompt, sub: s.every ? `Your /schedule, every ${s.every} at ${s.time}` : "Your /schedule, once", icon: <Clock className="size-3.5" />, cancel: () => api.scheduleCancel(agent.id, s.id) });
  }
  // What's off sinks to the bottom.
  items.sort((a, b) => Number(a.on === false) - Number(b.on === false) || a.at.localeCompare(b.at));
  const run = (key: string, f: () => Promise<unknown>) => { setWhich(key); act.run(f); };
  return (
    <Section title="Upcoming" icon={<AlarmClock className="size-3.5" />} hint={`What wakes ${agent.name} next. Wakes it set itself can be turned off and back on.`}>
      {items.length === 0 && <div className="rounded-xl border border-dashed border-line py-4 text-center text-[12.5px] text-fg-3">Nothing scheduled. It runs when you message it.</div>}
      <ol className="space-y-1.5">
        {items.map((it) => {
          const off = it.on === false;
          return (
            <li key={it.key} className={cx("flex items-start gap-3 rounded-xl border px-3 py-2 transition", off ? "border-dashed border-line" : "border-line bg-ink-850/60")}>
              <span className={cx("mt-0.5", off ? "text-fg-3" : "text-accent")}>{it.icon}</span>
              <div className={cx("min-w-0 flex-1", off && "opacity-55")}>
                <div className="flex items-baseline gap-2">
                  <span className="line-clamp-2 min-w-0 flex-1 break-words text-[13px] text-fg">{it.title}</span>
                  <span className="shrink-0 font-mono text-[11px] text-fg-2" title={fmtDayTime(it.at)}>
                    {off ? "off" : agent.running && it.key === "hb" && new Date(it.at).getTime() <= Date.now() ? "after this run" : nextRunText(it.at).replace(/^next /, "")}
                  </span>
                </div>
                <div className="break-words font-mono text-[10.5px] text-fg-3">{it.sub} · {it.note && <><span className={cx(it.on !== false && "text-warn")}>{it.note}</span> · </>}{fmtDayTime(it.at)}</div>
              </div>
              {it.toggle && <Switch on={!off} busy={act.busy && which === it.key} label={it.title} onChange={(v) => run(it.key, () => it.toggle!(v))} />}
              {it.cancel && (
                <ActionButton
                  variant="bare"
                  className="hit-44 mt-0.5 shrink-0 text-fg-3 hover:text-bad"
                  icon={<X className="size-3.5" />}
                  pending={act.busy && which === it.key}
                  disabled={act.busy}
                  aria-label="Cancel"
                  title="Cancel"
                  onClick={() => run(it.key, it.cancel!)}
                />
              )}
            </li>
          );
        })}
      </ol>
      <ErrorLine error={act.error} />
    </Section>
  );
}

/** The probes the agent added: shown, and each can be turned off. Only the agent adds or removes them. */
function Probes({ agent }: { agent: Agent }) {
  const probes = probesOf(agent);
  const checking = useAction();
  const toggling = useAction();
  const [which, setWhich] = useState<string | null>(null);
  const [result, setResult] = useState<string | null>(null);
  const [open, setOpen] = useState<Set<string>>(new Set());
  return (
    <Section
      title="Probes"
      icon={<ScanSearch className="size-3.5" />}
      hint={`Checks ${agent.name} set up for itself: read-only commands Loft runs at each heartbeat, with no model. It's woken only when one's output changes.`}
      action={
        probes.some((p) => p.enabled) && (
          <ActionButton
            variant="secondary"
            className="py-1 text-[11.5px]"
            icon={<RefreshCw className="size-3" />}
            pending={checking.busy}
            pendingLabel="Checking…"
            title="Run the probes now; the agent wakes only if one changed"
            onClick={() => checking.run(async () => {
              const r = await api.heartbeatCheck(agent.id);
              setResult(r.changed.length ? `Changed: ${r.changed.join(", ")}. ${agent.name} is waking up to look.` : "No change.");
            })}
          >
            Check now
          </ActionButton>
        )
      }
    >
      {result && <p className="text-[11.5px] text-fg-2">{result}</p>}
      <ErrorLine error={checking.error ?? toggling.error} />
      {probes.length === 0 && (
        <div className="rounded-xl border border-dashed border-line px-3 py-4 text-center text-[12px] leading-snug text-fg-3">
          None yet. {agent.name} adds one when it finds something worth watching, like its PRs' CI or new issues.
        </div>
      )}
      <ul className="space-y-1.5">
        {probes.map((p) => {
          const last = p.last;
          const isOpen = open.has(p.id);
          return (
            <li key={p.id} className={cx("rounded-xl border px-3 py-2 transition", p.enabled ? "border-line bg-ink-850/60" : "border-dashed border-line")}>
              <div className="flex items-start gap-3">
                <button
                  className={cx("min-w-0 flex-1 text-left", !p.enabled && "opacity-55")}
                  aria-expanded={isOpen}
                  onClick={() => setOpen((o) => { const n = new Set(o); if (!n.delete(p.id)) n.add(p.id); return n; })}
                >
                  <div className="flex items-center gap-1.5 text-[13px] text-fg">
                    <ChevronRight className={cx("size-3.5 shrink-0 text-fg-3 transition", isOpen && "rotate-90")} />
                    <span className="truncate">{p.name}</span>
                  </div>
                  {p.why && <div className="mt-0.5 pl-5 text-[11.5px] leading-snug text-fg-2">{p.why}</div>}
                  <div className="mt-1 flex items-start gap-1.5 pl-5 font-mono text-[10.5px] leading-4 text-fg-3">
                    {approvalNote(p) ? (
                      <span className={cx(p.enabled && "text-warn")}>{approvalNote(p)} · not run</span>
                    ) : !p.enabled ? (
                      <span>off · not run</span>
                    ) : last ? (
                      <>
                        <span className={cx("mt-[5px] size-1.5 shrink-0 rounded-full", last.error ? "bg-bad" : last.exit_code ? "bg-warn" : "bg-good")} />
                        <span className="min-w-0 break-words">{last.error ?? (last.changed_at ? `changed ${relTime(last.changed_at)} · ` : "") + `checked ${relTime(last.checked_at)}`}</span>
                      </>
                    ) : (
                      <span>not checked yet</span>
                    )}
                  </div>
                </button>
                <Switch on={p.enabled} busy={toggling.busy && which === p.id} label={p.name} onChange={(v) => { setWhich(p.id); toggling.run(() => api.probeToggle(agent.id, p.id, v)); }} />
              </div>
              {isOpen && (
                <div className="mt-2 space-y-1.5 pl-5">
                  <code className="block break-all rounded-lg bg-ink-950/60 px-2 py-1.5 font-mono text-[10.5px] text-fg-2">$ {p.command}</code>
                  {last && <pre className="max-h-40 overflow-auto whitespace-pre-wrap break-words rounded-lg bg-ink-950/60 px-2 py-1.5 font-mono text-[10.5px] text-fg-3">{last.output || "(no output)"}</pre>}
                </div>
              )}
            </li>
          );
        })}
      </ul>
    </Section>
  );
}

/** The probe and watch commands the user allowed for the agent: the same one runs again without asking. Each can be
 * removed, so it asks again; probes and watches already set keep running. */
export function AllowedCommands({ agent }: { agent: Agent }) {
  const commands = agent.heartbeat?.approved_commands ?? [];
  const removing = useAction();
  const [which, setWhich] = useState<string | null>(null);
  // Only once there's one: the card that asks points here.
  if (commands.length === 0) return null;
  return (
    <Section title="Allowed commands" icon={<ShieldCheck className="size-3.5" />} hint={`Probe and watch commands you allowed for ${agent.name}. The exact same command runs again without asking; remove one and it asks next time.`}>
      <ErrorLine error={removing.error} />
      <ul className="space-y-1.5">
        {commands.map((c) => (
          // 38px tall with a 6px gap: the remove buttons' 44px hit areas don't reach into each other.
          <li key={c} className="flex min-h-[38px] items-center gap-2 rounded-xl border border-line bg-ink-850/60 py-1.5 pl-3 pr-2">
            <code className="min-w-0 flex-1 whitespace-pre-wrap break-words font-mono text-[11px] leading-[18px] text-fg-2">$ {c}</code>
            <ActionButton
              variant="bare"
              className="hit-44 shrink-0 text-fg-3 hover:text-bad"
              icon={<Trash2 className="size-3.5" />}
              pending={removing.busy && which === c}
              disabled={removing.busy}
              aria-label={`Remove allowed command: ${c}`}
              title="Remove: it asks again next time"
              onClick={() => { setWhich(c); removing.run(() => api.forgetCommand(agent.id, c)); }}
            />
          </li>
        ))}
      </ul>
    </Section>
  );
}

/** What the chosen interval does for this agent, in one line: it depends on its probes. */
function cadenceLine(agent: Agent, interval: number): string {
  const probes = probesOf(agent).filter((p) => p.enabled).length;
  if (!interval) return `${agent.name} wakes only for your messages. It can't set its own wakes, and those it set wait until the heartbeat is back on.`;
  if (probes) return `Each check runs its ${plural(probes, "probe")}; ${agent.name} is woken only when one changed.`;
  return `Each check wakes ${agent.name}, unless it set its own next wake.`;
}

function Cadence({ agent, draft, set }: { agent: Agent; draft: Draft; set: <K extends keyof Draft>(k: K, v: Draft[K]) => void }) {
  const custom = !INTERVALS.some((i) => i.value === draft.interval_minutes);
  return (
    <Section title="Heartbeat" icon={<Bot className="size-3.5" />}>
      <div className="flex gap-2">
        <select className="input" value={custom ? "custom" : draft.interval_minutes} onChange={(e) => set("interval_minutes", e.target.value === "custom" ? 30 : Number(e.target.value))}>
          {INTERVALS.map((i) => <option key={i.value} value={i.value}>{i.value ? `Check ${i.label.toLowerCase()}` : "No heartbeat"}</option>)}
          <option value="custom">Custom…</option>
        </select>
        {custom && (
          <div className="relative w-32 shrink-0">
            <input type="number" min={1} className="input pr-10" value={draft.interval_minutes} onChange={(e) => set("interval_minutes", Math.max(1, Number(e.target.value)))} />
            <span className="absolute right-3 top-1/2 -translate-y-1/2 font-mono text-[11px] text-fg-3">min</span>
          </div>
        )}
      </div>
      <p className="text-[11.5px] leading-snug text-fg-3">{cadenceLine(agent, draft.interval_minutes)}</p>
      <QuietHours value={draft.quiet_hours} onChange={(v) => set("quiet_hours", v)} interval={draft.interval_minutes || 60} />
    </Section>
  );
}

// ---- Activity --------------------------------------------------------------

const OUTCOME: Record<string, { label: string; icon: React.ReactNode; node: string; text: string }> = {
  acted: { label: "Acted", icon: <Zap className="size-3" />, node: "bg-good text-ink-950", text: "text-good" },
  ack: { label: "Nothing to do", icon: <Moon className="size-3" />, node: "bg-ink-700 text-fg-2", text: "text-fg-2" },
  woke: { label: "Working", icon: <Loader2 className="size-3 animate-spin" />, node: "bg-info text-ink-950", text: "text-info" },
  error: { label: "Failed", icon: <AlertTriangle className="size-3" />, node: "bg-bad text-fg", text: "text-bad" },
};

type Entry = { kind: "wake"; beat: Beat } | { kind: "quiet"; beats: Beat[] };

/** Consecutive skipped checks fold into one quiet stretch; every wake is its own entry. Newest first. */
function entries(beats: Beat[]): Entry[] {
  const out: Entry[] = [];
  for (const b of beats) {
    const last = out[out.length - 1];
    if (b.outcome === "skipped" && last?.kind === "quiet") last.beats.push(b);
    else out.push(b.outcome === "skipped" ? { kind: "quiet", beats: [b] } : { kind: "wake", beat: b });
  }
  return out;
}

/** The last 24 hours in half-hour slots: a short grey tick for quiet checks, a tall coloured bar for a wake. */
function DayStrip({ beats }: { beats: Beat[] }) {
  const now = Date.now();
  const slots = Array.from({ length: 48 }, () => ({ quiet: 0, wakes: [] as string[] }));
  for (const b of beats) {
    const ago = now - new Date(b.at).getTime();
    if (ago < 0 || ago >= 86_400_000) continue;
    const s = slots[47 - Math.floor(ago / 1_800_000)];
    if (b.outcome === "skipped") s.quiet++;
    else s.wakes.push(b.outcome);
  }
  const color = (w: string[]) => (w.includes("error") ? "bg-bad" : w.includes("acted") ? "bg-good" : w.includes("woke") ? "bg-info" : "bg-fg-3");
  return (
    <div className="rounded-xl border border-line bg-ink-850/40 px-3 pb-2 pt-3">
      <div className="flex h-9 items-end gap-[2px]">
        {slots.map((s, i) => (
          <div key={i} className="flex h-full flex-1 flex-col justify-end" title={s.wakes.length || s.quiet ? `${plural(s.wakes.length, "wake")}, ${plural(s.quiet, "quiet check")}` : undefined}>
            {s.wakes.length > 0 ? (
              <div className={cx("h-full w-full rounded-sm", color(s.wakes))} />
            ) : s.quiet > 0 ? (
              <div className="h-1.5 w-full rounded-sm bg-fg-3/35" />
            ) : (
              <div className="h-px w-full bg-line" />
            )}
          </div>
        ))}
      </div>
      <div className="mt-1.5 flex justify-between font-mono text-[10px] text-fg-3">
        <span>24h ago</span>
        <span>12h</span>
        <span>now</span>
      </div>
    </div>
  );
}

/** The heartbeat's story: a day strip, then a timeline where wakes stand out and quiet checks fold away. */
function Activity({ beats, failed, onRetry, agent }: { beats: Beat[] | null; failed: string | null; onRetry: () => void; agent: Agent }) {
  const [more, setMore] = useState(false);
  const [open, setOpen] = useState<Set<number>>(new Set());
  const list = entries(beats ?? []);
  const shown = more ? list : list.slice(0, 10);
  const toggle = (id: number) => setOpen((o) => { const n = new Set(o); if (!n.delete(id)) n.add(id); return n; });
  return (
    <Section title="Activity" icon={<Bot className="size-3.5" />}>
      {!beats && (failed ? <ErrorLine error={failed} onRetry={onRetry} /> : <div className="skeleton h-24 rounded-xl" />)}
      {beats && beats.length === 0 && <div className="py-3 text-center text-[12.5px] text-fg-3">No checks yet.</div>}
      {beats && beats.length > 0 && (
        <>
          <DayStrip beats={beats} />
          <ol className="relative ml-[9px] border-l border-line pl-5">
            {shown.map((e) => {
              if (e.kind === "quiet") {
                const key = e.beats[0].id;
                const newest = e.beats[0], oldest = e.beats[e.beats.length - 1];
                const span = e.beats.length === 1 ? relTime(newest.at) : `${fmtClock(new Date(oldest.at))}–${fmtClock(new Date(newest.at))}`;
                return (
                  <li key={key} className="relative py-1.5">
                    <span className="absolute -left-[24.5px] top-[11px] size-2 rounded-full border border-fg-3/50 bg-ink-900" />
                    <button className="flex w-full items-center gap-1 text-left text-[11.5px] text-fg-3 hover:text-fg-2" aria-expanded={open.has(key)} onClick={() => toggle(key)}>
                      <span>{plural(e.beats.length, "quiet check")} · {span}</span>
                      <ChevronRight className={cx("size-3 shrink-0 transition", open.has(key) && "rotate-90")} />
                    </button>
                    {open.has(key) && (
                      <ul className="mt-1 space-y-0.5 font-mono text-[10.5px] text-fg-3">
                        {e.beats.map((b) => <li key={b.id}>{fmtClock(new Date(b.at))} · {b.reason}{b.detail && ` · ${b.detail}`}</li>)}
                      </ul>
                    )}
                  </li>
                );
              }
              const b = e.beat;
              const o = OUTCOME[b.outcome] ?? OUTCOME.acted;
              return (
                <li key={b.id} className="relative py-2.5">
                  <span className={cx("absolute -left-[30px] top-[11px] flex size-[19px] items-center justify-center rounded-full ring-4 ring-ink-900", o.node)}>{o.icon}</span>
                  <div className="flex items-baseline gap-2">
                    <span className={cx("text-[12px] font-medium", o.text)}>{o.label}</span>
                    <span className="min-w-0 flex-1 truncate text-[11px] text-fg-3" title={b.reason}>· {b.reason}</span>
                    <span className="shrink-0 font-mono text-[10.5px] text-fg-3" title={fmtDayTime(b.at)}>{relTime(b.at)}</span>
                  </div>
                  {b.detail && <p className="mt-1 line-clamp-3 text-[12.5px] leading-snug text-fg" title={b.detail}>{b.detail}</p>}
                  {b.outcome === "ack" && <p className="mt-0.5 text-[10.5px] text-fg-3">You weren't notified.</p>}
                  {b.outcome === "acted" && <p className="mt-0.5 flex items-center gap-1 text-[10.5px] text-fg-3"><Check className="size-3" /> Replied in the chat</p>}
                </li>
              );
            })}
          </ol>
          {list.length > 10 && <button className="btn-ghost text-[12px]" onClick={() => setMore(!more)}>{more ? "Show less" : "Show older"}</button>}
          <p className="text-[11px] text-fg-3">A wake's text is {agent.name}'s note, or the start of its reply.</p>
        </>
      )}
    </Section>
  );
}
