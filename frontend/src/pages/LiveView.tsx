import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type FocusEvent, type PointerEvent as ReactPointerEvent, type ReactNode } from "react";
import { Link, useSearchParams } from "react-router";
import { CircleAlert, Minus, Plus, Scan, TriangleAlert, Users } from "lucide-react";
import { agentsList, useAgents, usePermissions } from "../hooks/lists";
import { useLiveWork } from "../hooks/useLiveWork";
import { useMedia } from "../hooks/useMedia";
import { cx } from "../lib/format";
import { fmtDateTime, relTimeShort } from "../lib/time";
import { useNow } from "../lib/useNow";
import { isTyping } from "../lib/shortcuts";
import { deliveryWork, LINE_TONE, linePath, pendingAsks, type LineTone, type LiveCard, type LiveState, type LiveTeam } from "../lib/liveView";
import {
  bestLayout, boardTeams, CAPTION, CARDS_W, cardMid, clampPan, clampZoom, FAR, fitScale, fitView, FRAME, frameHeight, intoView, LEAD_SIZE, loadView, MAX_ZOOM, minZoom, NO_TEAM, saveView, teamView, zoomAt, ZOOM_STEP,
  type Rect, type Size, type View,
} from "../lib/liveBoard";
import { Sticker } from "../components/Sticker";
import { Count, PageHeader } from "../components/PageHeader";

const everyone = (t: LiveTeam) => ("lead" in t.hub ? [t.hub.lead, ...t.cards] : t.cards);
const countOf = (cards: LiveCard[], s: LiveState) => cards.filter((c) => c.state === s).length;

/** The title's counts across every team: who works, and who needs you when anyone does. "0 working" isn't drawn in the
 *  accent: it marks only the active thing. */
export function LiveCounts({ teams }: { teams: LiveTeam[] }) {
  const all = teams.flatMap(everyone);
  const working = countOf(all, "working");
  const needs = countOf(all, "needs_you");
  return (
    <>
      <Count tone={working > 0 ? "accent" : undefined}>{working} working</Count>
      {needs > 0 && <Count tone="warn">{needs} needs you</Count>}
    </>
  );
}

/** Each state's chip. Only Needs you and Error carry a status colour, next to their word; Working's dot is the live dot;
 *  Waiting has a hollow dot and Idle none. */
const TONE: Record<LiveState, { chip: string; dot: string | null }> = {
  needs_you: { chip: "border-warn/30 text-warn", dot: "bg-warn animate-pulse-soft" },
  error: { chip: "border-bad/30 text-bad", dot: "bg-bad" },
  working: { chip: "text-fg-2", dot: "bg-accent animate-pulse-soft" },
  waiting: { chip: "text-fg-2", dot: "border-[1.5px] border-fg-3" },
  idle: { chip: "text-fg-3", dot: null },
};

const reducedMotion = () => !!window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;

/**
 * The Live view: every team on one board, a frame each (`board-frame`), on a canvas that fills the window under the
 * header (`board-canvas`). Scroll or drag moves it, ⌘/Ctrl-scroll or pinch zooms around the pointer, and the
 * `zoom-control` and the keys + − 0 1 do the same. It opens at Fit, and its view is kept for the tab's session, so Back
 * from a chat returns to it. The agents list and Live work follow the event stream, so the page never needs a reload.
 * `?team=` (the Live view link from an agent's chat) opens it on that team: the board glides to its frame and rings it.
 */
export default function LiveViewPage() {
  const { items: agents, failed } = useAgents();
  const permissions = usePermissions().items;
  const now = useNow(30_000);
  const phone = useMedia("(max-width: 639px)");
  const focus = useSearchParams()[0].get("team");
  const asks = useMemo(() => pendingAsks(permissions ?? []), [permissions]);
  const { work: live } = useLiveWork(agents);
  const work = useMemo(() => deliveryWork(live), [live]);
  const teams = useMemo(() => (agents ? boardTeams(agents, asks, work) : []), [agents, asks, work]);
  const ready = !!agents && teams.length > 0;

  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="mx-auto w-full max-w-[1600px] px-5 max-sm:px-4">
        <PageHeader
          back={{ to: "/agents", label: "Agents" }}
          title="Live view"
          counts={ready && <LiveCounts teams={teams} />}
          subtitle="Every team at a glance: who is working, who is waiting and who needs you. Open a card for that agent's chat."
        />
      </div>
      {ready ? (
        <Board teams={teams} phone={phone} now={now} focus={focus} />
      ) : (
        <div className="relative min-h-0 flex-1 overflow-hidden border-t border-line bg-ink-900">
          {failed && !agents ? (
            <Centered>
              <div className="panel flex flex-wrap items-center justify-center gap-x-6 gap-y-3 px-5 py-5">
                <p role="alert" className="text-[13px] text-bad">Couldn't load the agents: {failed}</p>
                <button type="button" className="btn" onClick={() => agentsList.reload()}>Try again</button>
              </div>
            </Centered>
          ) : agents ? (
            <Centered>
              <div className="panel flex flex-col items-center gap-1.5 px-10 py-10 text-center">
                <Users className="mb-2 size-6 text-fg-2" aria-hidden />
                <p className="text-[13.5px] text-fg">No agents yet.</p>
                <p className="text-[12.5px] text-fg-2">Create one on the Agents page: it shows here with its team.</p>
              </div>
            </Centered>
          ) : (
            <>
              <div className="flex items-start justify-center gap-8 pt-16 max-sm:flex-col max-sm:gap-10 max-sm:px-4 max-sm:pt-12" aria-busy="true" aria-label="Loading the Live view">
                {[330, 430, 270].map((h, i) => (
                  <div key={h} className={cx("skeleton w-[300px] rounded-2xl max-sm:!h-[200px] max-sm:w-full", i === 2 && "max-sm:hidden")} style={{ height: h }} />
                ))}
              </div>
              <ZoomControl phone={phone} disabled z={1} />
            </>
          )}
        </div>
      )}
    </div>
  );
}

function Centered({ children }: { children: ReactNode }) {
  return <div className="absolute inset-0 grid place-items-center p-4">{children}</div>;
}

/** The canvas and the frames on it, placed in the columns that give the largest Fit, and its view. */
function Board({ teams, phone, now, focus }: { teams: LiveTeam[]; phone: boolean; now: number; focus: string | null }) {
  const canvasRef = useRef<HTMLDivElement>(null);
  const [canvas, setCanvas] = useState<Size>({ w: 0, h: 0 });
  const spec = phone ? FRAME.phone : FRAME.desktop;
  const heights = useMemo(() => teams.map((t) => frameHeight(t, phone)), [teams, phone]);
  const layout = useMemo(() => bestLayout(heights, canvas, spec.width, spec.gap), [heights, canvas, spec]);
  const board = layout.size;
  const fit = fitScale(board, canvas);
  const frames = useMemo<Rect[]>(() => layout.at.map((p, i) => ({ ...p, w: spec.width, h: heights[i] })), [layout, heights, spec]);

  const [view, setViewState] = useState<View | null>(() => loadView());
  const viewRef = useRef(view);
  const anim = useRef(0);
  const setView = useCallback((v: View) => {
    cancelAnimationFrame(anim.current);
    viewRef.current = v;
    setViewState(v);
  }, []);
  // The latest board, canvas and Fit, for the handlers that live across renders.
  const geo = useRef({ board, canvas, fit, frames, pad: spec.zoomPad });
  geo.current = { board, canvas, fit, frames, pad: spec.zoomPad };

  /** Glides to `to` over 240 ms (ease-out), or jumps with reduced motion. */
  const glide = useCallback((to: View) => {
    const from = viewRef.current;
    if (!from || reducedMotion()) return setView(to);
    cancelAnimationFrame(anim.current);
    const t0 = performance.now();
    const step = () => {
      const k = Math.min(1, Math.max(0, (performance.now() - t0) / 240));
      const e = 1 - (1 - k) ** 3;
      const v = k >= 1 ? to : { x: from.x + (to.x - from.x) * e, y: from.y + (to.y - from.y) * e, z: from.z + (to.z - from.z) * e, fit: to.fit };
      viewRef.current = v;
      setViewState(v);
      if (k < 1) anim.current = requestAnimationFrame(step);
    };
    anim.current = requestAnimationFrame(step);
  }, [setView]);

  /** A view moved by hand: clamped to the zoom range and so 96px of the board stays on the canvas. */
  const move = useCallback((v: View) => {
    const { board, canvas, fit } = geo.current;
    setView(clampPan({ ...v, z: clampZoom(v.z, fit) }, board, canvas));
  }, [setView]);
  const zoomBy = useCallback((k: number, px?: number, py?: number) => {
    const v = viewRef.current;
    const { canvas, fit } = geo.current;
    if (v) move(zoomAt(v, v.z * k, px ?? canvas.w / 2, py ?? canvas.h / 2, fit));
  }, [move]);
  const zoomTo = useCallback((z: number) => {
    const v = viewRef.current;
    if (v) zoomBy(z / v.z);
  }, [zoomBy]);
  const fitAll = useCallback(() => glide(fitView(geo.current.board, geo.current.canvas)), [glide]);
  const zoomToTeam = useCallback((i: number) => glide(teamView(geo.current.frames[i], geo.current.canvas, geo.current.pad)), [glide]);

  // The canvas's size, kept current.
  useLayoutEffect(() => {
    const el = canvasRef.current!;
    const read = () => {
      const r = el.getBoundingClientRect();
      setCanvas((c) => (c.w === r.width && c.h === r.height ? c : { w: r.width, h: r.height }));
    };
    read();
    const ro = new ResizeObserver(read);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  // At Fit (and on opening with no kept view) it fits again when the canvas or the board changes; otherwise it keeps its
  // zoom, only clamped.
  useLayoutEffect(() => {
    if (!canvas.w || !canvas.h) return;
    const v = viewRef.current;
    if (!v || v.fit) setView(fitView(board, canvas));
    else move(v);
  }, [board.w, board.h, canvas.w, canvas.h]); // eslint-disable-line react-hooks/exhaustive-deps

  useEffect(() => {
    if (view) saveView(view);
  }, [view]);

  // `?team=`: once the canvas is measured, glide to that team (over a kept view) and ring its frame for 2 s. A team
  // that's gone leaves the board as it opens.
  const [lit, setLit] = useState<string | null>(null);
  const focused = useRef<string | null>(null);
  useEffect(() => {
    if (!focus || focused.current === focus || !canvas.w || !canvas.h) return;
    focused.current = focus;
    const i = teams.findIndex((t) => t.team === focus);
    if (i < 0) return;
    zoomToTeam(i);
    setLit(focus);
  }, [focus, canvas.w, canvas.h, teams, zoomToTeam]);
  useEffect(() => {
    if (!lit) return;
    const t = setTimeout(() => setLit(null), 2000);
    return () => clearTimeout(t);
  }, [lit]);
  useEffect(() => () => cancelAnimationFrame(anim.current), []);

  // Scroll pans; ⌘/Ctrl-scroll (and a trackpad's pinch, which arrives as one) zooms around the pointer.
  useEffect(() => {
    const el = canvasRef.current!;
    const wheel = (e: WheelEvent) => {
      const v = viewRef.current;
      if (!v) return;
      e.preventDefault();
      const unit = e.deltaMode === 1 ? 16 : 1;
      if (e.ctrlKey || e.metaKey) {
        const r = el.getBoundingClientRect();
        // A mouse wheel's notch is ±100, a trackpad pinch's steps a few: clamped, a notch zooms about ×1.28, like + and −.
        zoomBy(Math.exp(-Math.max(-25, Math.min(25, e.deltaY * unit)) * 0.01), e.clientX - r.left, e.clientY - r.top);
      } else move({ ...v, x: v.x - e.deltaX * unit, y: v.y - e.deltaY * unit, fit: false });
    };
    el.addEventListener("wheel", wheel, { passive: false });
    return () => el.removeEventListener("wheel", wheel);
  }, [move, zoomBy]);

  // + − 0 1 anywhere you aren't typing and no dialog is open (as the app's shortcuts); the arrows while the canvas has focus.
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if (e.metaKey || e.ctrlKey || e.altKey || isTyping(e.target) || document.querySelector('[role="dialog"]')) return;
      const v = viewRef.current;
      if (!v) return;
      if (e.key === "+" || e.key === "=") zoomBy(ZOOM_STEP);
      else if (e.key === "-" || e.key === "_") zoomBy(1 / ZOOM_STEP);
      else if (e.key === "0") zoomTo(1);
      else if (e.key === "1") fitAll();
      else if (e.target === canvasRef.current && e.key.startsWith("Arrow")) {
        const d = 64;
        const [dx, dy] = { ArrowLeft: [d, 0], ArrowRight: [-d, 0], ArrowUp: [0, d], ArrowDown: [0, -d] }[e.key] ?? [0, 0];
        move({ ...v, x: v.x + dx, y: v.y + dy, fit: false });
      } else return;
      e.preventDefault();
    };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [fitAll, move, zoomBy, zoomTo]);

  // Drag pans and two fingers pinch. A press that moves under 5px stays a click; one that moved doesn't click.
  const pointers = useRef(new Map<number, { x: number; y: number }>());
  const dragged = useRef(false);
  // Pointers down on the canvas: a press focuses a card, and that focus mustn't move or zoom the board under it.
  const pressed = useRef(0);
  const onPointerDown = (e: ReactPointerEvent) => {
    if (e.pointerType === "mouse" && e.button !== 0) return;
    const ps = pointers.current;
    if (!ps.size) dragged.current = false;
    pressed.current++;
    ps.set(e.pointerId, { x: e.clientX, y: e.clientY });
    const start = { x: e.clientX, y: e.clientY };
    const el = canvasRef.current!;
    const pinch = () => {
      const [a, b] = [...ps.values()];
      return { d: Math.hypot(a.x - b.x, a.y - b.y), x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 };
    };
    const moveP = (m: PointerEvent) => {
      const last = ps.get(m.pointerId);
      if (!last) return;
      const before = ps.size === 2 ? pinch() : null;
      ps.set(m.pointerId, { x: m.clientX, y: m.clientY });
      if (!dragged.current && Math.hypot(m.clientX - start.x, m.clientY - start.y) < 5 && ps.size < 2) return;
      dragged.current = true;
      const v = viewRef.current;
      if (!v) return;
      if (before) {
        const after = pinch();
        const r = el.getBoundingClientRect();
        const z = zoomAt(v, v.z * (after.d / (before.d || 1)), after.x - r.left, after.y - r.top, geo.current.fit);
        move({ ...z, x: z.x + after.x - before.x, y: z.y + after.y - before.y });
      } else if (ps.size === 1) move({ ...v, x: v.x + m.clientX - last.x, y: v.y + m.clientY - last.y, fit: false });
    };
    const up = (u: PointerEvent) => {
      if (u.pointerId !== e.pointerId) return;
      ps.delete(u.pointerId);
      pressed.current--;
      window.removeEventListener("pointermove", moveP);
      window.removeEventListener("pointerup", up);
      window.removeEventListener("pointercancel", up);
    };
    window.addEventListener("pointermove", moveP);
    window.addEventListener("pointerup", up);
    window.addEventListener("pointercancel", up);
  };

  // A card that takes keyboard focus is brought into view; while far, its team is zoomed first. Focus from a press does
  // neither, so a drag that starts on a card moves the board as it is. The canvas itself never
  // scrolls: the browser may already have scrolled it to the card before this runs, so that scroll is undone here and the
  // card measured where it sits without it.
  const onFocus = (e: FocusEvent) => {
    const el = canvasRef.current!;
    const v = viewRef.current;
    if (!v || e.target === el || pressed.current > 0) return;
    const [sx, sy] = [el.scrollLeft, el.scrollTop];
    const c = el.getBoundingClientRect();
    const b = (e.target as HTMLElement).getBoundingClientRect();
    el.scrollLeft = 0;
    el.scrollTop = 0;
    // The card on the board, in board pixels.
    const r = { x: (b.left + sx - c.left - v.x) / v.z, y: (b.top + sy - c.top - v.y) / v.z, w: b.width / v.z, h: b.height / v.z };
    const { canvas, frames, pad } = geo.current;
    const frame = (e.target as HTMLElement).closest("[data-frame]");
    if (v.z < FAR && frame) return glide(intoView(teamView(frames[Number(frame.getAttribute("data-index"))], canvas, pad), r, canvas));
    const to = intoView(v, r, canvas);
    if (to !== v) move(to);
  };

  const v = view ?? { x: 0, y: 0, z: 1, fit: true };
  const dots = v.z >= 0.4;
  return (
    <div className="relative min-h-0 flex-1 border-t border-line bg-ink-900">
      <div
        ref={canvasRef}
        data-board-canvas
        tabIndex={0}
        role="region"
        aria-label="Every team"
        className="absolute inset-0 cursor-grab touch-none select-none overflow-hidden outline-none focus-visible:outline-solid focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-accent active:cursor-grabbing"
        style={dots ? { backgroundImage: "radial-gradient(circle, rgb(255 255 255 / 0.08) 1px, transparent 1.2px)", backgroundSize: `${22 * v.z}px ${22 * v.z}px`, backgroundPosition: `${v.x}px ${v.y}px` } : undefined}
        onPointerDown={onPointerDown}
        onClickCapture={(e) => {
          if (!dragged.current) return;
          e.preventDefault();
          e.stopPropagation();
          dragged.current = false;
        }}
        onDragStart={(e) => e.preventDefault()}
        onScroll={(e) => {
          e.currentTarget.scrollTop = 0;
          e.currentTarget.scrollLeft = 0;
        }}
        onFocus={onFocus}
      >
        <div data-board className="absolute left-0 top-0 origin-top-left" style={{ width: board.w, height: board.h, transform: `translate(${v.x}px, ${v.y}px) scale(${v.z})` }}>
          {teams.map((t, i) => (
            // The No team frame is keyed apart, so a real team named "No team" doesn't share its key.
            <Frame key={"name" in t.hub && t.hub.name === NO_TEAM && i === teams.length - 1 ? "\0no-team" : t.team} team={t} index={i} at={layout.at[i]} phone={phone} now={now} z={v.z} lit={lit === t.team} onZoom={zoomToTeam} />
          ))}
        </div>
      </div>
      <ZoomControl phone={phone} z={v.z} atMin={v.z <= minZoom(fit) + 1e-6} atMax={v.z >= MAX_ZOOM - 1e-6} onOut={() => zoomBy(1 / ZOOM_STEP)} onIn={() => zoomBy(ZOOM_STEP)} onReset={() => zoomTo(1)} onFit={fitAll} />
    </div>
  );
}

/** The `zoom-control`: − , the percentage (a click goes to 100%), + , then Fit; on a phone Fit alone, 44px high. − and +
 *  at the end of the range are `aria-disabled`, not `disabled`, so a key held on one keeps its focus. */
function ZoomControl({ phone, z, disabled, atMin, atMax, onOut, onIn, onReset, onFit }: { phone: boolean; z: number; disabled?: boolean; atMin?: boolean; atMax?: boolean; onOut?: () => void; onIn?: () => void; onReset?: () => void; onFit?: () => void }) {
  const btn = "inline-flex items-center justify-center rounded-full transition-colors hover:bg-white/[0.06] hover:text-fg disabled:pointer-events-none";
  return (
    <div role="group" aria-label="Zoom" className={cx("absolute bottom-4 right-4 flex items-center rounded-full border border-line-strong bg-ink-800 text-fg-2 shadow-xl shadow-black/40", phone ? "h-11" : "p-[3px]", disabled && "opacity-40")}>
      {!phone && (
        <>
          <button type="button" className={cx(btn, "size-[30px] aria-disabled:opacity-40")} title="Zoom out" aria-label="Zoom out" aria-disabled={atMin || undefined} disabled={disabled} onClick={onOut}><Minus className="size-4" aria-hidden /></button>
          <button type="button" className={cx(btn, "h-[30px] min-w-[52px] px-1 font-mono text-[11px] tabular-nums")} title="Zoom to 100%" aria-label="Zoom to 100%" disabled={disabled} onClick={onReset}>{Math.round(z * 100)}%</button>
          <button type="button" className={cx(btn, "size-[30px] aria-disabled:opacity-40")} title="Zoom in" aria-label="Zoom in" aria-disabled={atMax || undefined} disabled={disabled} onClick={onIn}><Plus className="size-4" aria-hidden /></button>
          <span className="mx-1 h-4 w-px bg-line-strong" aria-hidden />
        </>
      )}
      <button type="button" className={cx(btn, "gap-1.5 text-fg", phone ? "h-11 px-5 text-[13.5px]" : "h-[30px] px-2.5 text-[12.5px]")} title="Fit all teams" aria-label="Fit all teams" disabled={disabled} onClick={onFit}>
        <Scan className="size-4" aria-hidden />
        Fit
      </button>
    </div>
  );
}

/** A team's caption, above its frame's top-left corner: its name, then its counts, each after a dot. It never scales with
 *  the board (it is scaled back by 1/z) and is as wide as the frame on screen; narrower than 250px, the counts drop their
 *  words and the name truncates first. Below a third, it takes the gap above the frame on screen, never the frame above.
 *  A click zooms to the team. */
function Caption({ team, z, width, gap, onZoom }: { team: LiveTeam; z: number; width: number; gap: number; onZoom: () => void }) {
  const all = everyone(team);
  const counts = [
    { n: countOf(all, "working"), word: "working", tone: "text-accent", dot: "bg-accent" },
    { n: countOf(all, "needs_you"), word: "needs you", tone: "text-warn", dot: "bg-warn" },
    { n: countOf(all, "error"), word: "error", tone: "text-bad", dot: "bg-bad" },
  ].filter((c) => c.n > 0);
  const narrow = width * z < 250;
  return (
    <button
      type="button"
      data-caption
      aria-label={`Zoom to ${team.team}${counts.length ? `: ${counts.map((c) => `${c.n} ${c.word}`).join(", ")}` : ""}`}
      className="group absolute bottom-full left-0 flex origin-bottom-left cursor-pointer items-center gap-3 px-1 text-left"
      style={{ width: width * z, height: Math.min(CAPTION, (CAPTION + gap) * z), transform: `scale(${1 / z})` }}
      onClick={onZoom}
    >
      <span className="min-w-0 truncate text-[13px] font-medium text-fg transition-colors group-hover:text-accent">{team.team}</span>
      {counts.map((c) => (
        <span key={c.word} className={cx("flex shrink-0 items-center gap-1.5 font-mono text-[11px]", c.tone)} aria-hidden>
          <span className={cx("size-1.5 rounded-full", c.dot)} />
          {narrow ? c.n : `${c.n} ${c.word}`}
        </span>
      ))}
    </button>
  );
}

const STROKE: Record<LineTone, string> = { line: "stroke-line-strong", warn: "stroke-warn", bad: "stroke-bad" };

/** A `board-frame`: the caption above it, then the Lead's sticker and its lines to the cards that work, need you or
 *  failed; on a phone the Lead is a row on top and there are no lines. A team with no Lead has the cards alone. While far
 *  (under 60%) its cards are `far-card`s, its lines 3px, and a click anywhere in it zooms to it instead of opening. */
function Frame({ team: t, index, at, phone, now, z, lit, onZoom }: { team: LiveTeam; index: number; at: { x: number; y: number }; phone: boolean; now: number; z: number; lit: boolean; onZoom: (i: number) => void }) {
  const spec = phone ? FRAME.phone : FRAME.desktop;
  const far = z < FAR;
  const lead = "lead" in t.hub ? t.hub.lead : null;
  const cards = t.cards.length > 0 && (
    <ul className={cx("space-y-2", lead && !phone && "shrink-0")} style={lead && !phone ? { width: CARDS_W } : undefined} aria-label={`${t.team}'s agents`}>
      {t.cards.map((c) => (
        <li key={c.agent.id}>
          <Card card={c} now={now} far={far} />
        </li>
      ))}
    </ul>
  );
  return (
    <section
      aria-label={t.team}
      data-frame
      data-index={index}
      data-far={far || undefined}
      data-lit={lit || undefined}
      className={cx("absolute", far && "cursor-zoom-in [&_a]:cursor-zoom-in")}
      style={{ left: at.x, top: at.y, width: spec.width, paddingTop: CAPTION }}
      onClickCapture={(e) => {
        if (!far) return;
        e.preventDefault();
        e.stopPropagation();
        onZoom(index);
      }}
    >
      <div className={cx("relative rounded-2xl border border-line bg-ink-950/72 motion-safe:transition-shadow motion-safe:duration-500", lit && "ring-2 ring-accent")} style={{ padding: spec.pad }}>
        <Caption team={t} z={z} width={spec.width} gap={spec.gap} onZoom={() => onZoom(index)} />
        {phone ? (
          <>
            {lead && <PhoneLead card={lead} now={now} far={far} />}
            {lead && cards ? <div className="mt-3">{cards}</div> : cards}
          </>
        ) : lead ? (
          <div className="relative flex items-start gap-10">
            <svg aria-hidden="true" focusable="false" className="pointer-events-none absolute inset-0 size-full overflow-visible">
              {t.cards.map((c, i) => {
                const tone = LINE_TONE[c.state];
                return tone ? <path key={c.agent.id} d={linePath(LEAD_SIZE, LEAD_SIZE / 2, LEAD_SIZE + 40, cardMid(i))} fill="none" strokeWidth={far ? 3 : 1.5} className={STROKE[tone]} data-tone={tone} /> : null;
              })}
            </svg>
            <LeadSticker card={lead} far={far} />
            {cards}
          </div>
        ) : (
          cards
        )}
      </div>
    </section>
  );
}

/** "Loft Lead, Working: Handing out tickets · Build". */
const whatOf = (c: LiveCard) => (c.line ? `: ${c.step ? `${c.line} · ${c.step}` : c.line}` : "");
const wholeLine = (c: LiveCard) => `${c.agent.name}, ${c.label}${whatOf(c)}`;

/** The Lead's `state-mark` badge, on its sticker's top-right corner: a disc of the state's colour with its glyph, ringed
 *  in the frame's ink, 1.5 times larger while far; Idle has none. */
function StateBadge({ state, far }: { state: LiveState; far?: boolean }) {
  if (state === "idle") return null;
  const ring = cx("absolute -right-1 -top-1 grid place-items-center rounded-full ring-[3px] ring-ink-950", far && "scale-150");
  if (state === "needs_you") return <span className={cx(ring, "size-[22px] bg-warn text-[13px] font-bold leading-none text-ink-950")} aria-hidden>!</span>;
  if (state === "error") return <span className={cx(ring, "size-[22px] bg-bad text-ink-950")} aria-hidden><TriangleAlert className="size-3" strokeWidth={2.5} /></span>;
  if (state === "working") return <span className={cx(ring, "size-3 bg-accent animate-pulse-soft")} aria-hidden />;
  return <span className={cx(ring, "size-3 border-2 border-fg-3 bg-ink-950")} aria-hidden />;
}

/** The Lead on a desktop: its sticker alone, with its state mark, its name and activity in the tooltip. */
function LeadSticker({ card: c, far }: { card: LiveCard; far: boolean }) {
  return (
    <Link
      to={c.href}
      data-hub
      data-state={c.state}
      className={cx("relative block shrink-0", c.dim && "opacity-50 hover:opacity-100")}
      style={{ width: LEAD_SIZE, height: LEAD_SIZE }}
      title={wholeLine(c)}
      aria-label={`${c.agent.name}, Lead, ${c.label}${whatOf(c)}`}
    >
      <Sticker avatar={c.agent.avatar} lead size={LEAD_SIZE} />
      <StateBadge state={c.state} far={far} />
    </Link>
  );
}

/** The Lead on a phone, where nothing hovers: its sticker, its name and its state chip and time beside it; while far, its
 *  sticker with its state mark and its name. */
function PhoneLead({ card: c, now, far }: { card: LiveCard; now: number; far: boolean }) {
  return (
    <Link to={c.href} data-hub data-state={c.state} className={cx("flex items-center gap-3", c.dim && "opacity-50")} title={far ? wholeLine(c) : undefined} aria-label={`${c.agent.name}, Lead, ${c.label}${whatOf(c)}`}>
      <span className="relative shrink-0">
        <Sticker avatar={c.agent.avatar} lead size={56} />
        {far && <StateBadge state={c.state} far />}
      </span>
      {far ? (
        <span className="min-w-0 truncate text-[20px] font-medium tracking-[-0.01em] text-fg">{c.agent.name}</span>
      ) : (
        <div className="min-w-0 space-y-1">
          <div className="truncate text-[13.5px] text-fg">{c.agent.name}</div>
          <div className="flex items-center gap-2">
            <StateChip card={c} />
            <Since card={c} now={now} />
          </div>
        </div>
      )}
    </Link>
  );
}

/** A `far-card`'s look by state: the state is the card itself. */
const FAR_CARD: Record<LiveState, string> = {
  needs_you: "border-warn bg-warn text-ink-950",
  error: "border-bad bg-bad text-ink-950",
  working: "border-2 border-accent/60 bg-ink-850 text-fg",
  waiting: "border-line-strong bg-ink-850 text-fg-2",
  idle: "border-line-strong bg-ink-850 text-fg opacity-50",
};

/** A card's `state-mark` at its right end while far: the glyph that pairs the state's colour. */
function StateMark({ state }: { state: LiveState }) {
  if (state === "needs_you") return <CircleAlert className="size-[22px] shrink-0" strokeWidth={2.25} aria-hidden />;
  if (state === "error") return <TriangleAlert className="size-[22px] shrink-0" strokeWidth={2.25} aria-hidden />;
  if (state === "working") return <span className="size-3.5 shrink-0 rounded-full bg-accent animate-pulse-soft" aria-hidden />;
  if (state === "waiting") return <span className="size-3.5 shrink-0 rounded-full border-2 border-fg-3" aria-hidden />;
  return null;
}

function StateChip({ card }: { card: LiveCard }) {
  const tone = TONE[card.state];
  return (
    <span className={cx("chip shrink-0", tone.chip)}>
      {tone.dot && <span className={cx("size-1.5 rounded-full", tone.dot)} aria-hidden />}
      {card.label}
    </span>
  );
}

function Since({ card, now }: { card: LiveCard; now: number }) {
  const t = relTimeShort(card.since, now);
  return t ? <span className="shrink-0 font-mono text-[11px] tabular-nums text-fg-3" title={card.since ? `${card.label} since ${fmtDateTime(card.since)}` : undefined}>{t}</span> : null;
}

/** An agent's card, 60px high: sticker, name, state, its Delivery ticket and step or its status line, and since when.
 *  The title is cut first (never below its number), then the step, whole in its tooltip. It opens its Needs you item,
 *  or the agent's chat. Idle is dimmed.
 *  While far it is a `far-card`, in the same size and place: its sticker at 46px, its name and its state mark, the whole
 *  line in its tooltip and accessible name. Both are the same link, so one that has focus keeps it across the switch. */
function Card({ card: c, now, far }: { card: LiveCard; now: number; far: boolean }) {
  if (far)
    return (
      <Link
        to={c.href}
        data-state={c.state}
        data-far-card
        title={wholeLine(c)}
        aria-label={wholeLine(c)}
        className={cx("flex h-[60px] items-center gap-3 rounded-xl border pl-2 pr-4", FAR_CARD[c.state])}
      >
        <Sticker avatar={c.agent.avatar} size={46} />
        <span className="min-w-0 flex-1 truncate text-[20px] font-medium tracking-[-0.01em]">{c.agent.name}</span>
        <StateMark state={c.state} />
      </Link>
    );
  return (
    <Link
      to={c.href}
      data-state={c.state}
      data-line={LINE_TONE[c.state]}
      className={cx(
        "group flex h-[60px] items-center gap-3 rounded-xl border bg-ink-850 pl-2.5 pr-3.5 transition-colors hover:bg-ink-800",
        c.state === "needs_you" ? "border-warn/35" : c.state === "error" ? "border-bad/35" : "border-line-strong",
        c.dim && "opacity-50 hover:opacity-100",
      )}
    >
      <Sticker avatar={c.agent.avatar} size={32} />
      <div className="min-w-0 flex-1">
        <div className="flex items-center gap-2">
          <span className="min-w-0 truncate text-[13.5px] text-fg group-hover:text-accent">{c.agent.name}</span>
          <span className="ml-auto flex shrink-0 items-center gap-2">
            <StateChip card={c} />
            <Since card={c} now={now} />
          </span>
        </div>
        {c.line && (
          <div className="flex text-[12.5px] text-fg-2">
            <span className="min-w-[6ch] truncate">{c.line}</span>
            {c.step && (
              <span className="max-w-[calc(100%-6ch)] shrink-0 truncate" title={c.step}>
                <span className="whitespace-pre"> · </span>
                {c.step}
              </span>
            )}
          </div>
        )}
      </div>
    </Link>
  );
}
