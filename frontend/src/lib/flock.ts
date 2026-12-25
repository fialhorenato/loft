/** The Home's agent flock, without three.js: who floats where, how big, and what its tooltip says. */
import type { DeliverySummary } from "./specViews.ts";
import type { Agent } from "./api.ts";
import type { FlockAgent } from "../components/AgentFlock.tsx";

/** A sticker's place in the flock's box: `x` and `y` from 0 to 1 (y down), `depth` from 0 (far) to 1 (near), and its
 *  size as a share of the box's height. */
export type Spot = { x: number; y: number; depth: number; size: number };

/** A fixed pseudo-random number in [0, 1) for a seed, so the flock keeps its shape from one visit to the next. */
function jitter(seed: number): number {
  const s = Math.sin(seed * 127.1 + 311.7) * 43758.5453;
  return s - Math.floor(s);
}

/** How many stickers the flock shows: two bands of 6 on a phone, about the mockup's handful on a wide screen. */
export const FLOCK_MAX = { phone: 12, wide: 12 };

/** Who floats in the flock: every working agent, then idle ones while there's room (FLOCK_MAX), the rest left out.
 *  Keeps the order of `agents`. */
export function flockCast<T extends { working: boolean }>(agents: T[], phone: boolean): T[] {
  const room = Math.max(0, (phone ? FLOCK_MAX.phone : FLOCK_MAX.wide) - agents.filter((a) => a.working).length);
  let idle = 0;
  return agents.filter((a) => a.working || idle++ < room);
}

/** What the layout needs of each sticker. */
export type Flier = { working: boolean; lead: boolean };

/** A sticker's side as a share of the box's height, before the flock shrinks to fit: as in the approved mockup, 24% for
 *  a working agent and 16.5% for an idle one on a wide screen, the Lead a fifth larger; on a phone, 65% of that. */
export function flockSize(working: boolean, lead: boolean, phone: boolean): number {
  return (working ? 0.24 : 0.165) * (lead ? 1.2 : 1) * (phone ? 0.65 : 1);
}

/** How close two stickers' centres may be at rest, in the box's height: half their sides added, so the stickers
 *  (art, white border and shadow) never touch. */
export function apart(a: number, b: number): number {
  return (a + b) / 2;
}

/** The free space kept between a sticker and the box's edge, as a share of its side, so drifting or growing under the
 *  cursor never cuts it off. */
const EDGE = 0.08;

/** On a wide screen the flock keeps to the middle of its box, every place pulled 10% toward the centre: the same
 *  layout and sticker sizes in an area about 10% smaller. */
export const INSET = 0.9;

/** Where the title sits on a phone, as a share of the box's height, until the Home measures it. */
export const PHONE_TITLE: [number, number] = [0.32, 0.71];

/** The i-th point of the Halton sequence in base b: points that cover a square evenly without a visible grid. */
function halton(i: number, b: number): number {
  let f = 1;
  let r = 0;
  for (let k = i; k > 0; k = Math.floor(k / b)) {
    f /= b;
    r += f * (k % b);
  }
  return r;
}

/** The places a sticker may take on a wide screen, as shares of the free area. */
const CANDIDATES = Array.from({ length: 400 }, (_, i) => [halton(i + 1, 2), halton(i + 1, 3)]);

/** A placed sticker, in units of the box's height (x from 0 to the box's aspect). */
type Placed = { x: number; y: number; s: number; working: boolean };

/** Wide screen: each sticker, working ones and larger ones first, takes the free place farthest from the others (the
 *  working ones farthest from the other working ones, `gap` farther apart than `apart`), never closer than `apart`.
 *  Places are pulled toward the centre by `INSET` before they're measured. Null when one doesn't fit; with `squeeze` it
 *  then takes the least crowded place instead. */
function scatter(fliers: Flier[], sizes: number[], aspect: number, gap: number, squeeze: boolean): Placed[] | null {
  const order = fliers.map((_, i) => i).sort((a, b) => Number(fliers[b].working) - Number(fliers[a].working) || sizes[b] - sizes[a]);
  const out: Placed[] = new Array(fliers.length);
  const placed: Placed[] = [];
  for (const i of order) {
    const s = sizes[i];
    const w = fliers[i].working;
    const m = s / 2 + s * EDGE;
    let best: Placed | null = null;
    let bestScore = -Infinity;
    for (const [u, v] of CANDIDATES) {
      const x = aspect / 2 + (m + u * Math.max(0, aspect - 2 * m) - aspect / 2) * INSET;
      const y = 0.5 + (m + v * Math.max(0, 1 - 2 * m) - 0.5) * INSET;
      let room = Infinity;
      let spread = Infinity;
      for (const p of placed) {
        const d = Math.hypot(x - p.x, y - p.y);
        room = Math.min(room, d - apart(s, p.s));
        if (w && p.working) {
          spread = Math.min(spread, d);
          room = Math.min(room, d - apart(s, p.s) - gap);
        }
      }
      if (room < 0 && !squeeze) continue;
      // The first one sits a little left of and above the middle; the others spread out from it.
      const score = !placed.length ? -Math.hypot(u - 0.35, v - 0.4) : w && spread < Infinity ? spread : room;
      if (score > bestScore) {
        bestScore = score;
        best = { x, y, s, working: w };
      }
    }
    if (!best) return null;
    out[i] = best;
    placed.push(best);
  }
  return out;
}

/** Phone: two bands, above and below the title, taking turns so the working ones split between them. In each band the
 *  stickers share the width and step up and down, so neighbours fit closer. Null when they don't fit. */
function bands(fliers: Flier[], sizes: number[], aspect: number, title: [number, number], squeeze: boolean): Placed[] | null {
  const out: Placed[] = new Array(fliers.length);
  for (const band of [0, 1]) {
    const ids = fliers.map((_, i) => i).filter((i) => i % 2 === band);
    if (!ids.length) continue;
    const [top, bottom] = band ? [title[1], 1] : [0, title[0]];
    const big = Math.max(...ids.map((i) => sizes[i]));
    const step = Math.max(0, Math.min(big * 0.3, (bottom - top) / 2 - big / 2 - big * EDGE));
    const cell = aspect / ids.length;
    for (const [k, i] of slots(ids, fliers).entries()) {
      const s = sizes[i];
      const m = s / 2 + s * EDGE;
      const slack = Math.max(0, cell - s);
      const x = Math.min(aspect - m, Math.max(m, (k + 0.5) * cell + (jitter(i) - 0.5) * slack * 0.5));
      const y = (top + bottom) / 2 + ((k + band) % 2 ? step : -step);
      out[i] = { x, y, s, working: fliers[i].working };
    }
  }
  if (squeeze) return out;
  return out.every((p, i) => {
    const [top, bottom] = i % 2 ? [title[1], 1] : [0, title[0]];
    return p.y - p.s / 2 >= top && p.y + p.s / 2 <= bottom;
  }) && overlapFree(out)
    ? out
    : null;
}

/** A band's stickers in their order across it: the working ones spread out over the slots, the idle ones in between. */
function slots(ids: number[], fliers: Flier[]): number[] {
  const working = ids.filter((i) => fliers[i].working);
  const idle = ids.filter((i) => !fliers[i].working);
  const at = new Set(working.map((_, j) => Math.round(((j + 0.5) * ids.length) / working.length - 0.5)));
  return ids.map((_, k) => (at.has(k) ? working.shift()! : (idle.shift() ?? working.shift()!)));
}

/** Whether no two stickers are closer than `apart`. */
function overlapFree(ps: Placed[]): boolean {
  return ps.every((a, i) => ps.every((b, j) => j <= i || Math.hypot(a.x - b.x, a.y - b.y) >= apart(a.s, b.s) - 1e-9));
}

/** Where each sticker floats in a box of `aspect` (width over height), in the order of `fliers` (working agents first,
 *  as the Home passes them). Sizes come from `flockSize`; when the stickers don't fit `apart` from each other, they all
 *  shrink together until they do. On a wide screen two working stickers keep room for an idle one between them when
 *  that fits at the size they have, and give it up rather than shrink. On a phone, `title` is where the title sits (top and bottom, as shares of the box's
 *  height) and the stickers sit in the bands above and below it. */
export function flockSpots(fliers: Flier[], phone: boolean, aspect: number, title: [number, number] = PHONE_TITLE): Spot[] {
  if (!fliers.length) return [];
  const a = Math.max(0.05, aspect);
  let placed: Placed[] | null = null;
  for (let scale = 1; !placed; scale *= 0.92) {
    const sizes = fliers.map((f) => flockSize(f.working, f.lead, phone) * scale);
    const squeeze = scale < 0.2;
    if (phone) {
      placed = bands(fliers, sizes, a, title, squeeze);
      continue;
    }
    const idle = sizes.filter((_, i) => !fliers[i].working);
    if (idle.length) placed = scatter(fliers, sizes, a, Math.min(...idle), false);
    placed ??= scatter(fliers, sizes, a, 0, squeeze);
  }
  return placed.map((p, i) => {
    const near = jitter(i + 99);
    const depth = phone ? (p.working ? 0.6 + near * 0.4 : near * 0.4) : p.working ? 0.55 + near * 0.45 : near * 0.45;
    return { x: p.x / a, y: p.y, depth, size: p.s };
  });
}

/** A sticker's bounce away from its spot as the page scrolls, in pixels of the box with y up (as in the scene), and its
 *  velocity in pixels per 1/60 s. */
export type Bounce = { x: number; y: number; vx: number; vy: number };

/** The scroll reaction, as in the approved mockup (per 1/60 s): each scrolled pixel kicks a near sticker up by 0.06 px
 *  per frame and sways it sideways by up to 0.02; a spring of 0.012 pulls it back and 10% of its speed goes each frame.
 *  The rest are limits, so a fast or long scroll neither throws a sticker far nor distorts it. */
export const BOUNCE = {
  kick: 0.06,
  sway: 0.02,
  spring: 0.012,
  damping: 0.9,
  /** The largest scroll step that counts, in pixels: a jump (a tab switch, a resize) kicks like a quick flick. */
  step: 120,
  /** The farthest a sticker strays, as a share of the box's height, and its top speed. */
  reach: 0.25,
  speed: 30,
  /** The sway's and the scroll tilt's largest angles, in radians. */
  roll: 0.15,
  tilt: 0.2,
};

export const atRest = (): Bounce => ({ x: 0, y: 0, vx: 0, vy: 0 });

const clampTo = (v: number, max: number) => Math.max(-max, Math.min(max, v));

/** A scroll step's kick: up when the page scrolls down (with the content), stronger the nearer the sticker (`near`, 0
 *  far to 1 near), with a sideways sway of its own (`phase`). */
export function kick(b: Bounce, delta: number, near: number, phase: number): void {
  const d = clampTo(delta, BOUNCE.step);
  b.vy = clampTo(b.vy + d * BOUNCE.kick * (0.25 + 0.75 * near), BOUNCE.speed);
  b.vx = clampTo(b.vx + Math.sin(phase) * d * BOUNCE.sway, BOUNCE.speed);
}

/** The bounce `dt` seconds later: the spring pulls it back to its spot, and it never strays past `BOUNCE.reach` of the
 *  box's `height`. */
export function settle(b: Bounce, dt: number, height: number): void {
  const f = Math.min(3, Math.max(0, dt * 60));
  const keep = BOUNCE.damping ** f;
  const reach = BOUNCE.reach * height;
  b.vx = (b.vx - b.x * BOUNCE.spring * f) * keep;
  b.vy = (b.vy - b.y * BOUNCE.spring * f) * keep;
  b.x = clampTo(b.x + b.vx * f, reach);
  b.y = clampTo(b.y + b.vy * f, reach);
  // At the limit, the speed that pushes it further is gone.
  if (Math.abs(b.x) === reach && b.x * b.vx > 0) b.vx = 0;
  if (Math.abs(b.y) === reach && b.y * b.vy > 0) b.vy = 0;
}

/** The sway's roll for a sticker's sideways speed, in radians, within `BOUNCE.roll`. */
export const swayRoll = (b: Bounce) => -clampTo(b.vx * 0.02, BOUNCE.roll);

/** The page's scroll speed, as the flock feels it: each step adds its pixels, and 10% goes each 1/60 s. */
export const scrollSpeed = (speed: number, dt: number) => speed * BOUNCE.damping ** Math.min(3, Math.max(0, dt * 60));

/** The forward tilt for the page's scroll speed, in radians, within `BOUNCE.tilt`. */
export const scrollTilt = (speed: number) => -clampTo(speed * 0.003, BOUNCE.tilt);

/** What the flock needs of each Delivery: whether it's Stalled, and which agent is on which ticket. */
type Work = Pick<DeliverySummary, "state" | "agent_id" | "tickets">;

/** Deliveries no agent works on any more, or not yet. */
const QUIET = ["planned", "ready", "settled", "merged"];

/** The ticket an agent works on in a running Delivery, as "#604 Filter chips", or null. */
export function ticketOf(agentId: string, deliveries: Work[]): string | null {
  for (const d of deliveries) {
    if (QUIET.includes(d.state)) continue;
    const t = d.tickets.find((t) => t.agent_id === agentId && t.state !== "done" && t.state !== "closed");
    if (t) return `#${t.number} ${t.title}`;
  }
  return null;
}

/** Whether the agent is on a Stalled Delivery: its step or one of its tickets. */
export function onStalled(agentId: string, deliveries: Work[]): boolean {
  return deliveries.some((d) => d.state === "stalled" && (d.agent_id === agentId || d.tickets.some((t) => t.agent_id === agentId)));
}

/** A sticker's tooltip: "Dev · on #604 Filter chips", "Dev · working" or "Dev · idle"; "Dev · Stalled · on #604 …"
 *  when its red dot says it is on a Stalled Delivery, so the dot has its word. */
export function flockTip(name: string, working: boolean, ticket: string | null, stalled = false): string {
  return `${name} · ${stalled ? "Stalled · " : ""}${ticket ? `on ${ticket}` : working ? "working" : "idle"}`;
}

/** An agent's sticker in the Home's flock: a working agent has a dot, red with "Stalled" in its tooltip when its
 *  Delivery is Stalled. */
export function flockAgent(a: Pick<Agent, "id" | "name" | "role" | "running" | "avatar">, deliveries: Work[]): FlockAgent {
  const busy = !!a.running;
  const stalled = busy && onStalled(a.id, deliveries);
  return {
    id: a.id,
    svg: a.avatar.svg,
    lead: a.role === "lead",
    working: busy,
    dot: busy ? (stalled ? "bad" : "accent") : null,
    tip: flockTip(a.name, busy, ticketOf(a.id, deliveries), stalled),
  };
}
