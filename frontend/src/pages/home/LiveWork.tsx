import { useEffect, useMemo, useState, type CSSProperties } from "react";
import { Link } from "react-router";
import { Activity } from "lucide-react";
import { api, type Agent } from "../../lib/api";
import { cx } from "../../lib/format";
import { relTimeShort } from "../../lib/time";
import { useAgents } from "../../hooks/lists";
import { useLiveWork } from "../../hooks/useLiveWork";
import { useNow } from "../../lib/useNow";
import { useAction } from "../../lib/useAction";
import { barSegments, firstSentence, type Segment } from "../../lib/deliveryState";
import { progress, stepText, swapped, type LiveDelivery, type LiveWork as Work } from "../../lib/liveWork";
import { DeliveryButtons } from "../TaskActions";
import { DeliveryLine } from "../../components/DeliveryLine";
import { ErrorLine } from "../../components/Callout";
import { Sticker } from "../../components/Sticker";
import { toast } from "../../components/FloatingBar";

const SEGMENT: Record<Segment, string> = { done: "bg-good", active: "bg-accent", ci: "bg-info", you: "bg-warn", todo: "bg-ink-600" };

/** Live work: each Delivery under way in every project (Stalled first, then Waiting for CI and Paused, then running),
 *  who is on which ticket and since when; below, the agents running outside a Delivery and the idle ones, folded.
 *  Kept live by `useLiveWork`. */
export function LiveWork({ className, style }: { className?: string; style?: CSSProperties }) {
  const agents = useAgents().items;
  const { work, err, load } = useLiveWork(agents);
  const agentById = useMemo(() => new Map((agents ?? []).map((a) => [a.id, a])), [agents]);
  const now = useNow(30_000);
  const count = work?.deliveries.length ?? 0;
  return (
    <section className={cx("panel animate-rise overflow-hidden", className)} style={style} aria-label="Live work">
      <div className="flex items-center justify-between gap-3 border-b border-line px-5 py-3.5">
        <h2 className="text-[16px] font-medium tracking-[-0.01em]">Live work</h2>
        <span className="flex items-center gap-2">
          {work && count > 0 && (
            <span className="font-mono text-[11px] text-fg-3 tabular-nums">
              {count} {count === 1 ? "Delivery" : "Deliveries"}
            </span>
          )}
          <Link to="/live" className="btn-ghost -my-1.5 text-[12.5px]">Open live view</Link>
        </span>
      </div>
      {!work && !err && (
        <div className="space-y-3 p-5" aria-busy="true" aria-label="Loading Live work">
          {[0, 1, 2].map((i) => (
            <div key={i} className="space-y-2.5">
              <div className="skeleton h-4 w-1/3 rounded-lg" />
              <div className="skeleton h-1.5 rounded-lg" />
              <div className="skeleton h-4 w-1/2 rounded-lg" />
            </div>
          ))}
        </div>
      )}
      {!work && err && (
        <div className="flex flex-wrap items-center gap-3 px-5 py-5">
          <p className="min-w-0 flex-1 text-[13px] text-bad">Couldn't load Live work: {err}</p>
          <button type="button" className="btn" onClick={load}>Try again</button>
        </div>
      )}
      {work && count === 0 && (
        <div className="flex flex-col items-center gap-1.5 px-5 py-10 text-center">
          <Activity className="pop-in mb-2 size-6 text-fg-2" aria-hidden />
          <p className="text-[13.5px] text-fg-2">No Delivery is running.</p>
          <p className="text-[12.5px] text-fg-3">Start one from a spec in Issues. Agents working outside a Delivery show here too.</p>
        </div>
      )}
      {work && count > 0 && (
        <ul>
          {work.deliveries.map((d) => (
            <DeliveryRow key={`${d.repo}#${d.spec}`} d={d} agentById={agentById} now={now} />
          ))}
        </ul>
      )}
      {work && (work.outside.length > 0 || work.idle.length > 0) && <Others work={work} agentById={agentById} now={now} />}
    </section>
  );
}

/** One Delivery: its spec's title (which opens the spec), its project, Pause / Resume / Reopen as the server allows,
 *  a segment per ticket, its state line unless it simply runs, and a line per agent on one of its steps. Pause and
 *  Resume swap the row's state at once; the server's answer, or the next read, settles it. */
function DeliveryRow({ d: from, agentById, now }: { d: LiveDelivery; agentById: Map<string, Agent>; now: number }) {
  const [over, setOver] = useState<LiveDelivery | null>(null);
  useEffect(() => setOver(null), [from]);
  const d = over ?? from;
  const a = useRowActions(d, setOver);
  const tone = d.state_line?.tone;
  const stalled = tone === "stalled";
  // Paused or stalled, the tickets in play don't move.
  const still = stalled || tone === "paused";
  const segments = barSegments(d);
  const { done, total } = progress(d);
  const title = "text-[14px] text-fg underline decoration-white/20 underline-offset-4 transition-colors hover:text-accent hover:decoration-accent/40 truncate";
  return (
    <li className="relative border-b border-line px-5 py-4 last:border-0" data-live-delivery={tone ?? d.state}>
      {stalled && <span aria-hidden className="absolute inset-y-0 left-0 w-[2px] bg-bad" />}
      <div className="flex min-h-[30px] items-center gap-2.5">
        {d.issue_id ? (
          <Link to={`/issues/${d.issue_id}`} className={title}>{d.title}</Link>
        ) : (
          <a href={`https://github.com/${d.repo}/issues/${d.spec}`} target="_blank" rel="noreferrer" className={title}>{d.title}</a>
        )}
        <span className="chip shrink-0">{d.project}</span>
        <div className="ml-auto flex shrink-0 items-center gap-1">{d.issue_id && <DeliveryButtons d={d} a={a} secondary />}</div>
      </div>
      {segments.length > 0 && (
        <div className="mt-3 flex items-center gap-3">
          <div className="flex h-1.5 flex-1 gap-[3px]" role="img" aria-label={`${done} of ${total} tickets done`}>
            {segments.map((x, i) => (
              <i
                key={i}
                className={cx("seg-fill flex-1 rounded-full", still && x === "active" ? "bg-fg-3" : SEGMENT[x], x === "active" && !still && "seg-sweep")}
                style={{ animationDelay: `${i * 60}ms` }}
              />
            ))}
          </div>
          <span className="shrink-0 font-mono text-[11px] text-fg-2 tabular-nums">{done}/{total}</span>
        </div>
      )}
      {tone && tone !== "running" && (
        <div className="mt-2.5 flex items-start gap-2">
          {stalled && <span aria-hidden className="mt-[6px] size-2 shrink-0 animate-pulse-soft rounded-full bg-bad" />}
          <DeliveryLine d={d} />
        </div>
      )}
      {d.steps.length > 0 && (
        <ul className="mt-2.5 space-y-1.5">
          {d.steps.map((s) => {
            const who = agentById.get(s.agent_id);
            return (
              <li key={`${s.agent_id}:${s.ticket ?? s.what}`} className="flex min-w-0 items-center gap-2.5 text-[13px]" data-live-step>
                <Link to={`/agents/${encodeURIComponent(s.agent_id)}`} className="shrink-0" aria-label={`Open ${s.agent_name}`}>
                  {who ? <Sticker avatar={who.avatar} lead={who.role === "lead"} shared={!!who.shared_by} size={22} /> : <span className="block size-[22px] rounded-full bg-ink-700" />}
                </Link>
                <span className="shrink-0 text-fg">{s.agent_name}</span>
                {s.ticket !== null ? (
                  <>
                    <span className="shrink-0"><span className="text-fg-3">on </span><span className="text-fg-2">#{s.ticket}</span></span>
                    {/* The title only takes the room left over, so the step shrinks only once the title is down to
                        "x…"; it never goes narrower than that, and a title as short as that never shrinks. */}
                    {s.title && (
                      <span className={cx("-ml-1.5 truncate text-fg-2", s.title.length > 3 ? "min-w-[2.5em] max-w-fit grow basis-0" : "shrink-0")} title={stepText(s)}>
                        {s.title}
                      </span>
                    )}
                    {s.step && <span className="-ml-1.5 min-w-0 truncate text-fg-2" title={stepText(s)}>· {s.step}</span>}
                  </>
                ) : (
                  <span className="min-w-0 truncate text-fg-2">{stepText(s)}</span>
                )}
                <span className="ml-auto shrink-0 pl-2 font-mono text-[11px] text-fg-3 tabular-nums">{relTimeShort(s.since, now)}</span>
              </li>
            );
          })}
        </ul>
      )}
      <ErrorLine error={a.error} className="mt-2" />
    </li>
  );
}

/** Pause, Resume and Reopen on a row, in the shape DeliveryButtons takes: the row swaps at once, a toast says what the
 *  server did, and a refusal puts the row back with the reason under it. */
function useRowActions(d: LiveDelivery, setOver: (d: LiveDelivery | null) => void) {
  const pause = useAction();
  const resume = useAction();
  const reopen = useAction();
  const all = [pause, resume, reopen];
  const run = (x: ReturnType<typeof useAction>, call: typeof api.pauseIssueDelivery, swap?: "pause" | "resume") => {
    if (!d.issue_id) return;
    const id = d.issue_id;
    for (const y of all) y.setError(null);
    if (swap) setOver(swapped(d, swap));
    x.run(async () => {
      try {
        const r = await call(id);
        // The answer is the card's Delivery: its `spec` is a flag there, so the row keeps its own number.
        setOver({ ...d, ...r, spec: d.spec, steps: swap === "pause" ? [] : d.steps });
        toast(firstSentence(r.message).head);
      } catch (e) {
        setOver(null);
        throw e;
      }
    });
  };
  return {
    pause: () => run(pause, api.pauseIssueDelivery, "pause"),
    resume: () => run(resume, api.resumeIssueDelivery, "resume"),
    reopen: () => run(reopen, api.reopenIssueDelivery),
    pending: { pause: pause.busy, resume: resume.busy, reopen: reopen.busy },
    busy: all.some((x) => x.busy),
    said: null,
    error: pause.error ?? resume.error ?? reopen.error,
  };
}

/** Below the Deliveries: the agents running outside one (sticker, name, what it does, since when), then the idle
 *  ones folded behind "▸ N idle agents", which open in a cascade with faded stickers. */
function Others({ work, agentById, now }: { work: Work; agentById: Map<string, Agent>; now: number }) {
  const [open, setOpen] = useState(false);
  const idle = work.idle.map((id) => agentById.get(id)).filter((x): x is Agent => !!x);
  return (
    <div className="border-t border-line px-5 py-4">
      {work.outside.length > 0 && (
        <>
          <div className="eyebrow mb-2.5">Outside a Delivery</div>
          <ul className="mb-3 space-y-1.5">
            {work.outside.map((o) => {
              const who = agentById.get(o.agent_id);
              // The live status line, when the agents list has it: it changes more often than Live work is read.
              const what = who?.status_text || o.what;
              return (
                <li key={o.agent_id} className="flex min-w-0 items-center gap-2.5 text-[13px]" data-live-outside>
                  <Link to={`/agents/${encodeURIComponent(o.agent_id)}`} className="shrink-0" aria-label={`Open ${o.agent_name}`}>
                    {who ? <Sticker avatar={who.avatar} lead={who.role === "lead"} shared={!!who.shared_by} size={22} /> : <span className="block size-[22px] rounded-full bg-ink-700" />}
                  </Link>
                  <span className="shrink-0 text-fg">{o.agent_name}</span>
                  {what && (
                    <>
                      <span aria-hidden className="shrink-0 text-fg-3">·</span>
                      <span className="min-w-0 truncate text-fg-2">{what}</span>
                    </>
                  )}
                  <span className="ml-auto shrink-0 pl-2 font-mono text-[11px] text-fg-3 tabular-nums">{relTimeShort(o.since, now)}</span>
                </li>
              );
            })}
          </ul>
        </>
      )}
      {idle.length > 0 && (
        <>
          <button type="button" className="-ml-1 inline-flex items-center gap-1.5 rounded-full px-1 py-0.5 text-[12.5px] text-fg-3 transition-colors hover:text-fg" aria-expanded={open} onClick={() => setOpen(!open)}>
            <span aria-hidden className={cx("inline-block text-[11px] leading-none transition-transform", open && "rotate-90")}>▸</span>
            {idle.length} idle agent{idle.length === 1 ? "" : "s"}
          </button>
          {open && (
            <ul className="mt-2 space-y-1.5" data-live-idle>
              {idle.map((x, i) => (
                <li key={x.id} className="flex animate-rise" style={{ animationDelay: `${i * 40}ms` }}>
                  <Link to={`/agents/${encodeURIComponent(x.id)}`} className="group inline-flex items-center gap-2.5 text-[13px] text-fg-2 transition-colors hover:text-fg">
                    <Sticker avatar={x.avatar} lead={x.role === "lead"} shared={!!x.shared_by} size={22} className="opacity-45 group-hover:opacity-100" />
                    {x.name}
                  </Link>
                </li>
              ))}
            </ul>
          )}
        </>
      )}
    </div>
  );
}
