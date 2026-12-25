import type { ReactNode } from "react";
import { Link } from "react-router";
import { cx } from "../lib/format";
import { fmtDuration, relTimeShort } from "../lib/time";
import { useAgents } from "../hooks/lists";
import { useLiveWork } from "../hooks/useLiveWork";
import { eventWords, liveTickets, roundNow, roundOf, thread, ticketTone, ticketWord, type LiveTicket, type ThreadLine } from "../lib/loftflowLive";
import { CHECK_ROLES, type FlowRole } from "../lib/loftflow";
import { RunTimer } from "./RunTimer";
import { Sticker } from "./Sticker";

/** The tickets of `project`'s Deliveries, kept live like the Home's Live work. */
export function useFlowLive(project: string) {
  const { work, err, load } = useLiveWork(useAgents().items);
  return { tickets: work ? liveTickets(work.deliveries, project) : null, err, load };
}

/** The role an agent has on the team, by its id (any of the role's agents): the graph's nodes are roles. */
export const roleOfAgent = (role: (r: string) => FlowRole) => (id: string) => ["dev", ...CHECK_ROLES].find((r) => role(r).agent?.ids.includes(id)) ?? null;

/** How long a line took, "6m" or "40s": minutes drop their seconds. */
export const tookText = (ms: number | null | undefined) => (ms === null || ms === undefined ? "" : fmtDuration(ms).replace(/m \d+s$/, "m"));

/** Live's side of the graph: the ticket chips and, with all tickets, the list of tickets in Delivery, else the picked
 *  ticket's thread. On a phone it's the list, or the thread under the graph with a way back to the list. */
export function LivePane({ tickets, err, onRetry, sel, onSel, at, onAt, role, phone }: {
  tickets: { moving: LiveTicket[]; finished: LiveTicket[] } | null;
  err: string | null;
  onRetry: () => void;
  sel: LiveTicket | null;
  onSel: (n: number | null) => void;
  at: number | null;
  onAt: (at: number | null) => void;
  role: (r: string) => FlowRole;
  phone: boolean;
}) {
  if (!tickets) {
    return err ? (
      <div className="flex flex-wrap items-center gap-3">
        <p role="alert" className="min-w-0 flex-1 text-[13px] text-bad [overflow-wrap:anywhere]">Couldn't load Live: {err}</p>
        <button type="button" className="btn" onClick={onRetry}>Try again</button>
      </div>
    ) : (
      <div aria-busy="true" aria-label="Loading the tickets in Delivery" className="space-y-2">
        {[0, 1, 2].map((i) => <div key={i} className="skeleton h-9 rounded-lg" />)}
      </div>
    );
  }
  const all = [...tickets.moving, ...tickets.finished];
  if (all.length === 0) {
    return (
      <div>
        <div className="text-[16px] font-medium leading-tight">No Delivery is running</div>
        <p className="mt-1.5 text-[12.5px] text-fg-3">Tickets show here as they move through the flow. Start a Delivery from a spec on the Issues board.</p>
        <Link to="/issues" className="btn mt-3">Open Issues</Link>
      </div>
    );
  }
  // On a phone, the way back to the list sits above the graph.
  if (phone && sel) return <Thread t={sel} at={at} onAt={onAt} role={role} />;
  return (
    <div>
      {!phone && (
        <div role="group" aria-label="Tickets" className="flex flex-wrap gap-1.5">
          <Chip on={!sel} onClick={() => onSel(null)}>All</Chip>
          {all.map((t) => (
            <Chip key={t.number} on={sel?.number === t.number} onClick={() => onSel(t.number)} label={`#${t.number} ${t.title}`}>
              {t.done ? <span className="text-good">✓</span> : <span aria-hidden className={cx("size-1.5 rounded-full", { you: "bg-warn", moving: "bg-accent motion-safe:animate-pulse-soft", waiting: "bg-fg-3" }[ticketTone(t) as "you"])} />}#{t.number}
            </Chip>
          ))}
        </div>
      )}
      {sel ? (
        <Thread t={sel} at={at} onAt={onAt} role={role} />
      ) : (
        <>
          {tickets.moving.length > 0 && <List title="Moving now" tickets={tickets.moving} onSel={onSel} />}
          {tickets.finished.length > 0 && <List title="Finished" tickets={tickets.finished} onSel={onSel} />}
        </>
      )}
    </div>
  );
}

function Chip({ on, onClick, label, children }: { on: boolean; onClick: () => void; label?: string; children: ReactNode }) {
  return (
    <button type="button" aria-pressed={on} aria-label={label} onClick={onClick} className={cx("chip hit-44 inline-flex items-center gap-1.5 text-[11.5px] focus-visible:outline-2 focus-visible:outline-accent", on ? "border-fg-3 bg-white/10 text-fg" : "bg-ink-900 hover:text-fg")}>
      {children}
    </button>
  );
}

/** The tickets moving now, or those finished: each its title (up to two lines), then where it is, its round and since
 *  when. Accent and a dot for one an agent is on, warn for one that waits for you. */
function List({ title, tickets, onSel }: { title: string; tickets: LiveTicket[]; onSel: (n: number) => void }) {
  return (
    <section aria-label={title} className="mt-4">
      <div className="eyebrow mx-2.5 mb-1">{title}</div>
      <ul>
        {tickets.map((t) => {
          const since = t.log[0]?.at;
          const tone = ticketTone(t);
          return (
            <li key={t.number}>
              <button type="button" onClick={() => onSel(t.number)} className="block w-full rounded-[10px] px-2.5 py-[7px] text-left transition-colors hover:bg-white/[0.025] focus-visible:outline-2 focus-visible:outline-accent">
                <b className="line-clamp-2 text-[13.5px] font-medium leading-snug [overflow-wrap:anywhere]">#{t.number} {t.title}</b>
                <span className="mt-0.5 flex min-w-0 items-center gap-1.5 font-mono text-[11px] text-fg-3">
                  {tone === "done" && <span aria-hidden className="text-good">✓</span>}
                  {tone === "moving" && <span aria-hidden className="size-[7px] shrink-0 rounded-full bg-accent motion-safe:animate-pulse-soft" />}
                  <span className={cx("min-w-0 truncate", { done: "text-good", you: "text-warn", moving: "text-accent", waiting: "text-fg-2" }[tone])}>{ticketWord(t)}</span>
                  <span className="shrink-0">
                    · {t.done ? `${t.rounds + 1} ${t.rounds ? "rounds" : "round"}` : roundOf(t)}
                    {since && ` · ${relTimeShort(since)}`}
                  </span>
                </span>
              </button>
            </li>
          );
        })}
      </ul>
    </section>
  );
}

const ICON = {
  ok: <span className="w-3.5 shrink-0 text-center text-[12px] text-good">✓</span>,
  fail: <span className="w-3.5 shrink-0 text-center text-[12px] text-bad">✗</span>,
  run: <span className="w-3.5 shrink-0 text-center text-[12px] text-accent motion-safe:animate-star">✻</span>,
};

/** A ticket's rounds, line by line: tapping one shows the flow at that moment, with that line's node lit; the lines
 *  after it dim. The last line (what runs now, or its end) goes back to now. */
function Thread({ t, at, onAt, role }: { t: LiveTicket; at: number | null; onAt: (at: number | null) => void; role: (r: string) => FlowRole }) {
  const lines = thread(t, roleOfAgent(role));
  const who = (by: string) => {
    if (by === "ci") return <span className="w-5 shrink-0 text-center font-mono text-[10.5px] text-fg-3">CI</span>;
    const r = role(by);
    return r.agent ? <Sticker avatar={r.agent.avatar} size={20} /> : <span className="size-5 shrink-0 rounded-full border border-dashed border-fg-3/60" />;
  };
  // The CI's tag names it: its line says only what happened.
  const name = (by: string) => by !== "ci" && <span className="shrink-0">{role(by).label}</span>;
  const LINE = "flex w-full items-center gap-2 rounded-[9px] px-2 py-[5px] text-left text-[13px] focus-visible:outline-2 focus-visible:outline-accent";
  const line = (l: ThreadLine, i: number) => {
    switch (l.kind) {
      case "round":
        return <li key={i} className="eyebrow mx-2 mb-[3px] mt-2.5">Round {l.n}{!t.done && l.n === roundNow(t) ? " · now" : ""}</li>;
      case "loop":
        return (
          <li key={i} className={cx("flex items-center gap-2 px-2 py-[5px] text-[12.5px]", l.toYou ? "text-warn" : "text-bad", at !== null && l.at > at && "opacity-40")}>
            <span aria-hidden className="w-3.5 shrink-0 text-center">{l.toYou ? "!" : "↩"}</span>
            {l.toYou ? "Too many rounds. Waits for you." : "Back to the Dev. Every check runs again."}
          </li>
        );
      case "wait":
        return <li key={i} className={cx("flex items-center gap-2 px-2 py-[5px] text-[13px]", t.state === "needs_human" ? "text-warn" : "text-fg-2")}><span aria-hidden className="w-3.5 shrink-0 text-center text-fg-3">…</span>{l.word}</li>;
      case "event": {
        const failed = l.what === "changes";
        return (
          <li key={i}>
            <button type="button" aria-current={at === l.at || undefined} onClick={() => onAt(l.at)} className={cx(LINE, at === l.at ? "bg-white/[0.07]" : "hover:bg-white/[0.025]", at !== null && l.at > at && "opacity-40")}>
              {failed ? ICON.fail : ICON.ok}
              {who(l.by)}
              {name(l.by)}
              <span className="min-w-0 text-fg-2">{eventWords(l.by, l.what)}</span>
              <span className="ml-auto shrink-0 font-mono text-[11.5px] text-fg-3">{tookText(l.took)}</span>
            </button>
            {failed && l.note && !(at !== null && l.at > at) && <p className="mb-1 ml-[30px] mr-2 text-[12px] text-fg-3 [overflow-wrap:anywhere]">{l.note}</p>}
          </li>
        );
      }
      case "now":
      case "ci":
        return (
          <li key={i}>
            <button type="button" aria-current={at === null || undefined} onClick={() => onAt(null)} className={cx(LINE, at === null ? "bg-white/[0.07]" : "hover:bg-white/[0.025]")}>
              {ICON.run}
              {l.kind === "now" ? l.by && <>{who(l.by)}{name(l.by)}</> : who("ci")}
              <span className="min-w-0 text-fg-2">{l.kind === "now" ? "Working" : "Waiting"}</span>
              <span aria-hidden className="ml-auto shrink-0 font-mono text-[11.5px] text-fg-3">{l.since && <RunTimer startedAt={l.since} />}</span>
            </button>
          </li>
        );
      case "done":
        return (
          <li key={i}>
            <button type="button" aria-current={at === null || undefined} onClick={() => onAt(null)} className={cx(LINE, at === null ? "bg-white/[0.07]" : "hover:bg-white/[0.025]")}>
              {ICON.ok}
              <span>Passed every check</span>
            </button>
          </li>
        );
    }
  };
  return (
    <section aria-label={`#${t.number} ${t.title}`}>
      {/* The only place the whole title shows: it wraps. */}
      <div className="mx-2 mb-0.5 mt-3.5">
        <b className="block text-[14px] font-medium leading-snug [overflow-wrap:anywhere]">#{t.number} {t.title}</b>
        <span className={cx("font-mono text-[11px]", t.state === "needs_human" ? "text-warn" : "text-fg-3")}>{ticketWord(t)}</span>
      </div>
      <ol aria-label="Rounds">{lines.map(line)}</ol>
      <p className="mx-2 mt-3 text-[12px] text-fg-3">Tap a line to see the flow at that moment.</p>
    </section>
  );
}
