import { useCallback, useEffect, useId, useLayoutEffect, useRef, useState, type CSSProperties, type ReactNode } from "react";
import { Link } from "react-router";
import { Check, Send } from "lucide-react";
import { api } from "../../lib/api";
import { useLiveConnection, useServerEvents, type ServerEvent } from "../../lib/events";
import { cx } from "../../lib/format";
import { relTimeShort } from "../../lib/time";
import { useAction } from "../../lib/useAction";
import { answerBody, idsChanged, type NeedsYouAction, type NeedsYouItem, type NeedsYouList, type Place } from "../../lib/needsYou";
import { doneText, forYou, loadError, mustRead, rowActions, rowText, type Tone } from "../../lib/forYou";
import { ErrorLine } from "../../components/Callout";
import { toast } from "../../components/FloatingBar";

const DOT: Record<Tone, string> = { good: "bg-good", warn: "bg-warn", bad: "bg-bad", info: "bg-info" };
const LABEL: Record<Tone, string> = { good: "text-good/85", warn: "text-warn/85", bad: "text-bad/85", info: "text-info/85" };
/** How long a resolved row takes to slide out and collapse (`.row-out`). */
const OUT_MS = 320;

/** For you: the most urgent Needs you items in four groups, each with its main action, kept live. A resolved row
 *  slides out, and the list reloads to bring the next one up. */
export function ForYou({ className, style }: { className?: string; style?: CSSProperties }) {
  const live = useLiveConnection();
  const [list, setList] = useState<NeedsYouList | null>(null);
  const [err, setErr] = useState<string | null>(null);
  // Rows resolved here: sliding out, then left out until the list no longer has them.
  const [leaving, setLeaving] = useState<Set<string>>(new Set());
  const [gone, setGone] = useState<Set<string>>(new Set());
  const shown = useRef<string[]>([]);
  const load = useCallback(() => {
    api
      .needsYouList()
      .then((l) => {
        shown.current = l.items.map((i) => i.id);
        setList(l);
        setErr(null);
        setGone((g) => new Set([...g].filter((id) => shown.current.includes(id))));
      })
      .catch((e) => setErr(loadError(e)));
  }, []);
  // The first read, then again on each reconnect: events sent while offline are lost.
  useEffect(() => {
    if (live) load();
  }, [live, load]);
  useServerEvents(
    useCallback(
      (e: ServerEvent) => {
        if (e.type === "resync" || (e.type === "needs_you" && idsChanged(shown.current, e.ids))) load();
      },
      [load],
    ),
  );
  const resolved = (id: string, note: string) => {
    toast(note);
    setLeaving((s) => new Set(s).add(id));
    setTimeout(() => {
      setGone((s) => new Set(s).add(id));
      setLeaving((s) => {
        const next = new Set(s);
        next.delete(id);
        return next;
      });
      load();
    }, OUT_MS);
  };

  const groups = list ? forYou(list.items, undefined, gone) : [];
  const total = list ? list.items.filter((i) => !gone.has(i.id)).length : 0;
  return (
    <section className={cx("panel animate-rise overflow-hidden", className)} style={style} aria-label="For you">
      <div className="flex items-center justify-between gap-3 border-b border-line px-5 py-3.5">
        <h2 className="text-[16px] font-medium tracking-[-0.01em]">For you</h2>
        {total > 0 && (
          <Link to="/needs-you" className="btn-ghost -mr-2.5 text-[12.5px]">
            See all <span className="font-mono tabular-nums">{total}</span> →
          </Link>
        )}
      </div>
      {!list && !err && (
        <div className="space-y-3 p-5" aria-busy="true" aria-label="Loading For you">
          {[0, 1, 2].map((i) => <div key={i} className="skeleton h-14 rounded-lg" />)}
        </div>
      )}
      {!list && err && (
        <div className="flex flex-wrap items-center gap-3 px-5 py-5">
          <p className="min-w-0 flex-1 text-[13px] text-bad">Couldn't load Needs you: {err}</p>
          <button type="button" className="btn" onClick={load}>Try again</button>
        </div>
      )}
      {list && groups.length === 0 && (
        <div className="flex flex-col items-center gap-1.5 px-5 py-10 text-center">
          <Check className="pop-in mb-2 size-6 text-fg-2" aria-hidden />
          <p className="text-[13.5px] text-fg-2">Nothing needs you.</p>
          <p className="text-[12.5px] text-fg-3">Merges, approvals, blocked work and questions show up here.</p>
        </div>
      )}
      <div className="divide-y divide-line">
      {groups.map((g) => (
        <div key={g.key} data-for-you-group={g.key}>
          <div className={cx("eyebrow border-b border-line px-5 py-2.5", LABEL[g.tone])}>
            {g.label} · <span className="tabular-nums">{g.items.filter((i) => !leaving.has(i.id)).length}</span>
          </div>
          <ul>
            {g.items.map((i) => (
              <Row key={i.id} item={i} tone={g.tone} leaving={leaving.has(i.id)} onResolved={(note) => resolved(i.id, note)} />
            ))}
          </ul>
        </div>
      ))}
      </div>
    </section>
  );
}

/** A place in this app, or another site in a new tab. */
function Go({ place, className, title, children }: { place: Place | null; className?: string; title?: string; children: ReactNode }) {
  if (!place) return <span className={className} title={title}>{children}</span>;
  if ("to" in place) return <Link to={place.to} className={className} title={title}>{children}</Link>;
  return <a href={place.href} target="_blank" rel="noreferrer" className={className} title={title}>{children}</a>;
}

/** What an approval approves, in mono under the row's title, clamped to 3 lines until `all`. `onClamped` reports
 *  whether part of it is hidden, measured again whenever the box changes size (a resize, a rotation, a zoom) or the
 *  fonts load, so a narrower box can't hide lines from a ready Approve; opened, it shows whole (the server keeps it
 *  under 2000 characters). */
function Approving({ text, all, onClamped }: { text: string; all: boolean; onClamped: (clamped: boolean) => void }) {
  const box = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const el = box.current;
    if (!el || all) return;
    let live = true;
    const measure = () => {
      if (live) onClamped(el.scrollHeight > el.clientHeight + 1);
    };
    measure();
    const seen = new ResizeObserver(measure);
    seen.observe(el);
    document.fonts?.ready.then(measure);
    return () => {
      live = false;
      seen.disconnect();
    };
  }, [text, all, onClamped]);
  return (
    <div className="mt-2 rounded-xl border border-line bg-white/[0.03] px-3 py-2">
      {/* The clamp sits inside the padding, so no sliver of a fourth line shows. */}
      <div ref={box} data-for-you-approves className={cx("whitespace-pre-wrap font-mono text-[12px] text-fg-2 [overflow-wrap:anywhere]", !all && "line-clamp-3")}>
        {text}
      </div>
    </div>
  );
}

/** One item: a dot in its group's colour, its title (which opens it), a mono line, and its main action. Answer opens
 *  the reply field in the row; an approval shows what it approves above its buttons. */
function Row({ item, tone, leaving, onResolved }: { item: NeedsYouItem; tone: Tone; leaving: boolean; onResolved: (note: string) => void }) {
  const { main, deny, open, what } = rowActions(item, window.location.hostname);
  const text = rowText(item);
  const act = useAction();
  const [doing, setDoing] = useState<string | null>(null);
  const [answering, setAnswering] = useState(false);
  const [answer, setAnswer] = useState("");
  // An approval's text: whether part of it is hidden (until measured, assume so) and whether the user opened it all.
  const [clamped, setClamped] = useState(true);
  const [all, setAll] = useState(false);
  // Only an Approve on the row waits (a cut text's main button opens the item instead).
  const held = main?.kind === "call" && mustRead(what, clamped, all);
  const toggleId = useId();
  const send = (a: NeedsYouAction, body?: Record<string, unknown>) => {
    setDoing(a.kind);
    act.run(async () => {
      const r = await api.needsYouCall(a, body);
      // A reply on an issue nobody works on stays a note there.
      onResolved(body && "text" in body && "delivered_to" in r && r.delivered_to === null ? "Kept as a note on the issue: no agent is on it." : doneText(a.kind));
    });
  };
  const pending = (a: NeedsYouAction) => act.busy && doing === a.kind;
  const button = (a: NeedsYouAction, label: string, primary: boolean, wait = false) => (
    <button
      type="button"
      className={cx(primary ? "btn-primary" : "btn", pending(a) && "animate-breathe disabled:opacity-100")}
      disabled={act.busy || leaving || wait}
      aria-busy={pending(a)}
      title={wait ? "Show all and read it first" : a.label !== label ? a.label : undefined}
      aria-describedby={wait ? toggleId : undefined}
      onClick={() => send(a)}
    >
      {label}
    </button>
  );
  return (
    <li className={cx("grid grid-rows-[1fr] border-b border-line last:border-0", leaving && "row-out")} data-for-you-item={item.type}>
      <div className="min-h-0 overflow-hidden">
        {/* An approval's text sits between its title and its buttons, which then take their own line below it. */}
        <div className={cx("group flex gap-3 px-5 py-3 transition-colors hover:bg-white/[0.025]", what ? "flex-wrap items-start" : "items-center")}>
          <span className={cx("size-2 shrink-0 rounded-full", DOT[tone], what && "mt-1.5")} aria-hidden />
          <div className="min-w-0 flex-1">
            <Go place={open} title={text.full} className="block truncate text-[13.5px] text-fg transition-colors group-hover:text-accent">
              {text.title}
            </Go>
            <div className="mt-0.5 truncate font-mono text-[11px] text-fg-3">
              {[...text.meta, relTimeShort(item.created_at)].join(" · ")}
            </div>
            {what && <Approving text={what} all={all} onClamped={setClamped} />}
          </div>
          <div className={cx("flex shrink-0 items-center gap-2", what && "w-full flex-wrap justify-end pl-5")}>
            {/* Beside the buttons, so a waiting Approve says why where the eye is (a title never shows on touch). */}
            {what && (clamped || all) && (
              <button type="button" id={toggleId} className="btn-ghost mr-auto text-[12px]" onClick={() => setAll(!all)}>
                {all ? "Show less" : held ? "Show all to approve" : "Show all"}
              </button>
            )}
            {deny && button(deny.action, deny.label, false)}
            {main?.kind === "call" && button(main.action, main.label, true, held)}
            {main?.kind === "answer" && !answering && (
              <button type="button" className="btn-primary" disabled={act.busy || leaving} onClick={() => setAnswering(true)}>
                {main.label}
              </button>
            )}
            {main?.kind === "open" && (
              <Go place={main.place} className="btn-primary">
                {main.label}
              </Go>
            )}
          </div>
        </div>
        {main?.kind === "answer" && answering && (
          <form
            className="flex items-end gap-2 px-5 pb-3 pl-10"
            onSubmit={(e) => {
              e.preventDefault();
              if (answer.trim()) send(main.action, answerBody(main.action, answer.trim()));
            }}
          >
            <textarea
              autoFocus
              rows={2}
              value={answer}
              onChange={(e) => setAnswer(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Escape") setAnswering(false);
              }}
              placeholder={item.agent ? `Reply to ${item.agent.name}` : "Your reply"}
              className="input min-w-0 flex-1 resize-y text-[13px]"
            />
            <button type="submit" className={cx("btn-primary", pending(main.action) && "animate-breathe disabled:opacity-100")} disabled={act.busy || !answer.trim()} aria-busy={pending(main.action)}>
              <Send className="size-3.5" /> Send
            </button>
            <button type="button" className="btn-ghost text-[12.5px]" onClick={() => setAnswering(false)}>
              Cancel
            </button>
          </form>
        )}
        <ErrorLine error={act.error} className="px-5 pb-3 pl-10" />
      </div>
    </li>
  );
}
