/** The Live view's board without React: its frames (a team each), where they sit, and the zoom and pan maths. */
import { liveTeam, type Ask, type DeliveryWork, type LiveAgent, type LiveTeam } from "./liveView.ts";
import { teamOf } from "./team.ts";

type Store = Pick<Storage, "getItem" | "setItem">;

/** The frame of the agents with no team. */
export const NO_TEAM = "No team";

/** A frame's width and padding, and the gap between frames, in board pixels: 600 wide on a desktop, 372 on a phone.
 *  `zoomPad` is the margin left around a team zoomed to, on the canvas: 12px on a phone, so it shows at about 100%. */
export const FRAME = { desktop: { width: 600, pad: 20, gap: 56, zoomPad: 24 }, phone: { width: 372, pad: 16, gap: 32, zoomPad: 12 } } as const;
/** The caption above a frame, part of its height. */
export const CAPTION = 28;
/** The frame's 1px border, each side. */
export const BORDER = 1;
export const CARD_H = 60;
export const CARD_GAP = 8;
export const LEAD_SIZE = 72;
/** On a phone the Lead is a row on top, its sticker 56px, 12px above the cards. */
export const PHONE_LEAD = 56;
export const PHONE_LEAD_GAP = 12;
/** The Lead's column and the gap the hub lines cross, before the cards. */
export const LEAD_COL = LEAD_SIZE + 40;
/** The cards' width beside the Lead on a desktop: what is left inside the border and padding (446px). */
export const CARDS_W = FRAME.desktop.width - 2 * BORDER - 2 * FRAME.desktop.pad - LEAD_COL;

/** Every team as a frame, biggest first, then A–Z, and the agents with no team in a last "No team" frame with no hub. */
export function boardTeams(agents: LiveAgent[], asks: Map<string, Ask> = new Map(), work: Map<string, DeliveryWork> = new Map()): LiveTeam[] {
  const size = new Map<string, number>();
  for (const a of agents) size.set(teamOf(a), (size.get(teamOf(a)) ?? 0) + 1);
  const named = [...size.keys()]
    .filter(Boolean)
    .sort((a, b) => size.get(b)! - size.get(a)! || a.localeCompare(b, undefined, { sensitivity: "base" }))
    .map((t) => liveTeam(agents, t, asks, work));
  if (!size.has("")) return named;
  const loose = liveTeam(agents.map((a) => (teamOf(a) || a.role !== "lead" ? a : { ...a, role: "dev" as const })), "", asks, work);
  return [...named, { ...loose, team: NO_TEAM, hub: { name: NO_TEAM } }];
}

/** A frame's height with its caption and border (cards are a fixed 60px, so nothing is measured): on a desktop the
 *  taller of the Lead's sticker and its cards; on a phone the Lead's row on top of the cards. */
export function frameHeight(t: LiveTeam, phone = false): number {
  const n = t.cards.length;
  const cards = n ? n * CARD_H + (n - 1) * CARD_GAP : 0;
  const lead = "lead" in t.hub;
  const body = phone ? (lead ? PHONE_LEAD + (n ? PHONE_LEAD_GAP : 0) : 0) + cards : Math.max(lead ? LEAD_SIZE : 0, cards);
  return CAPTION + 2 * BORDER + 2 * (phone ? FRAME.phone.pad : FRAME.desktop.pad) + body;
}

/** Where a card's middle is in its frame's body, from the body's top. */
export const cardMid = (i: number) => i * (CARD_H + CARD_GAP) + CARD_H / 2;

export type Size = { w: number; h: number };
export type Layout = { at: { x: number; y: number }[]; size: Size };

/** Frames, in order, each into the shortest of `cols` columns (the leftmost on a tie). */
export function placeFrames(heights: number[], cols: number, width: number, gap: number): Layout {
  const tops = Array<number>(Math.max(1, cols)).fill(0);
  const at = heights.map((h) => {
    const c = tops.indexOf(Math.min(...tops));
    const p = { x: c * (width + gap), y: tops[c] };
    tops[c] += h + gap;
    return p;
  });
  const used = Math.min(tops.length, heights.length);
  return { at, size: { w: used ? used * width + (used - 1) * gap : 0, h: heights.length ? Math.max(...tops) - gap : 0 } };
}

/** The margin Fit leaves around the board, on the canvas. */
export const FIT_PAD = 24;

/** The scale that shows the whole board in the canvas, never above 100%. */
export function fitScale(board: Size, canvas: Size): number {
  if (!board.w || !board.h || canvas.w <= 2 * FIT_PAD || canvas.h <= 2 * FIT_PAD) return 1;
  return Math.min(1, (canvas.w - 2 * FIT_PAD) / board.w, (canvas.h - 2 * FIT_PAD) / board.h);
}

/** The column count that gives the largest Fit, and its placement. */
export function bestLayout(heights: number[], canvas: Size, width: number, gap: number): Layout {
  let best: Layout | null = null;
  let bestZ = -1;
  for (let cols = 1; cols <= Math.max(1, heights.length); cols++) {
    const l = placeFrames(heights, cols, width, gap);
    const z = canvas.w > 0 && canvas.h > 0 ? Math.min((canvas.w - 2 * FIT_PAD) / l.size.w, (canvas.h - 2 * FIT_PAD) / l.size.h) : 0;
    if (z > bestZ + 1e-9) [best, bestZ] = [l, z];
  }
  return best!;
}

/** Where the board is on the canvas: a board point p shows at p × z + (x, y). `fit` is set while it is at Fit, so a
 *  resize fits it again. */
export type View = { x: number; y: number; z: number; fit: boolean };

export const MAX_ZOOM = 2;
/** The lowest zoom: Fit, or 25% when Fit is larger. */
export const minZoom = (fit: number) => Math.min(fit, 0.25);
export const clampZoom = (z: number, fit: number) => Math.min(MAX_ZOOM, Math.max(minZoom(fit), z));

/** How much of the board always stays on the canvas. */
export const KEEP = 96;

/** The view moved back so at least 96px of the board stays on the canvas in each direction. */
export function clampPan(v: View, board: Size, canvas: Size): View {
  const keepX = Math.min(KEEP, board.w * v.z);
  const keepY = Math.min(KEEP, board.h * v.z);
  const x = Math.min(canvas.w - keepX, Math.max(keepX - board.w * v.z, v.x));
  const y = Math.min(canvas.h - keepY, Math.max(keepY - board.h * v.z, v.y));
  return x === v.x && y === v.y ? v : { ...v, x, y };
}

/** The board fitted and centred on the canvas. */
export function fitView(board: Size, canvas: Size): View {
  const z = fitScale(board, canvas);
  return { x: (canvas.w - board.w * z) / 2, y: (canvas.h - board.h * z) / 2, z, fit: true };
}

/** Zoomed to `z` (clamped) around the canvas point (px, py), which stays put. */
export function zoomAt(v: View, z: number, px: number, py: number, fit: number): View {
  const nz = clampZoom(z, fit);
  const k = nz / v.z;
  return { x: px - (px - v.x) * k, y: py - (py - v.y) * k, z: nz, fit: false };
}

/** The zoom steps of − and + and their keys. */
export const ZOOM_STEP = 1.25;

const KEY = "loft:live-board-view";

/** The view kept for this tab's session, so Back from a chat returns to it. */
export function loadView(storage?: Store): View | null {
  try {
    const v = JSON.parse((storage ?? sessionStorage).getItem(KEY) ?? "null");
    return v && [v.x, v.y, v.z].every(Number.isFinite) && v.z > 0 ? { x: v.x, y: v.y, z: v.z, fit: !!v.fit } : null;
  } catch {
    return null;
  }
}

export function saveView(v: View, storage?: Store) {
  try {
    (storage ?? sessionStorage).setItem(KEY, JSON.stringify(v));
  } catch {
    /* storage unavailable */
  }
}

/** Under this zoom the board is far: cards show their sticker, name and state mark, and a click zooms to a team. */
export const FAR = 0.6;

export type Rect = { x: number; y: number; w: number; h: number };

/** The view that zooms to a team's frame (a board rect): all of it, centred, when that is 70% or more (100% at most);
 *  else a taller team fits its width (100% at most), from its top. */
export function teamView(f: Rect, canvas: Size, pad = FIT_PAD): View {
  const all = Math.min(1, (canvas.w - 2 * pad) / f.w, (canvas.h - 2 * pad) / f.h);
  if (all >= 0.7) return { x: (canvas.w - f.w * all) / 2 - f.x * all, y: (canvas.h - f.h * all) / 2 - f.y * all, z: all, fit: false };
  const z = Math.min(1, (canvas.w - 2 * pad) / f.w);
  return { x: (canvas.w - f.w * z) / 2 - f.x * z, y: pad - f.y * z, z, fit: false };
}

/** The view moved the least so the board rect `r` sits at least `m` px inside the canvas; the same view when it does. */
export function intoView(v: View, r: Rect, canvas: Size, m = 16): View {
  const [l, t] = [r.x * v.z + v.x, r.y * v.z + v.y];
  const [rt, b] = [l + r.w * v.z, t + r.h * v.z];
  const dx = l < m ? m - l : rt > canvas.w - m ? canvas.w - m - rt : 0;
  const dy = t < m ? m - t : b > canvas.h - m ? canvas.h - m - b : 0;
  return dx || dy ? { ...v, x: v.x + dx, y: v.y + dy, fit: false } : v;
}
