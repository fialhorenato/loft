// Where the agent graph's parts sit on its canvas (#1032), from the canvas width W: the wide layout (W ≥ 700) is the
// mockup's 1280 frame, the compact one its 390 frame scaled to W. Every box is its centre x, centre y, width, height.
import { labelWords, type GraphRole, type GraphRow } from "./loftflow.ts";

export type Box = { x: number; y: number; w: number; h: number };
/** A role's node. `stacked`: its sticker above its name (narrow); `bare`: too narrow for the line under the name. `tag`:
 *  its label pill on the edge into it, in full words (none in a wrapped frame: its line says the label). */
export type LaidNode = GraphRole & Box & { stacked: boolean; bare: boolean; tag: Box | null };
/** A row: a single node, or a check step's frame `[x1, y1, x2, y2]` around its nodes; `wrapped` when they take more
 *  than one line in it. */
export type LaidRow = GraphRow & { nodes: LaidNode[]; frame: [number, number, number, number] | null; wrapped?: boolean };
export type Edge = { d: string; arrow: boolean };
export type Layout = {
  width: number;
  height: number;
  start: Box;
  end: Box;
  rows: LaidRow[];
  edges: Edge[];
  /** The fail loop: its first path runs into the Dev with the arrowhead, the others join it from below. */
  loop: string[];
  /** The loop's caption beside it (W ≥ 850), else none: the legend line under the canvas says it. */
  note: { x: number; y: number } | null;
  /** "+ Add a check step", on the spine under the last check step (or under the Dev), in a band of its own. */
  add: { x: number; y: number } | null;
};

type Sizes = { spine: number; fx1: number; fx2: number; col: number; r: number; pill: number; startW: number; endW: number; node: number; ghost: number; single: number; gap: number; into: number; out: number; between: number; pad: number; ng: number; nm: number };

const WIDE: Sizes = { spine: 330, fx1: 22, fx2: 638, col: 676, r: 14, pill: 28, startW: 124, endW: 150, node: 50, ghost: 48, single: 214, gap: 24, into: 53, out: 43, between: 44, pad: 13, ng: 25, nm: 13 };

function sizes(w: number): Sizes {
  if (w >= 700) return WIDE;
  const fx1 = w < 340 ? 12 : 24;
  const fx2 = w - 40;
  return { spine: (fx1 + fx2) / 2, fx1, fx2, col: w - 20, r: 12, pill: 26, startW: 112, endW: 144, node: 46, ghost: 44, single: Math.min(236, fx2 - fx1), gap: 20, into: 35, out: 27, between: 44, pad: 10, ng: 10, nm: 6 };
}

/** A stacked node's height (with a label's two lines under its name when its frame wraps), and the widest and the
 *  narrowest a node in a frame gets: under 64 a name like "Designer" breaks, so the frame wraps instead. */
const STACKED = 80;
const STACKED_LABEL = 94;
const MAX_IN_FRAME = 200;
const MIN_IN_FRAME = 64;
/** A frame's nodes sit this far under its top border: its caption, a mark pill and the arrowheads into them all clear. */
const FRAME_TOP = 20;
/** An edge into a wrapped frame stops this far above its border, so its arrowhead clears the caption. */
const INTO_FRAME = 10;
const TOP = 12;
/** A label pill's width: Geist Mono 10.5 is about 6.3 px a character, plus its padding and border. */
const tagWidth = (label: string) => Math.ceil(labelWords(label).length * 6.3 + 16);

const vb = (a: number, b: number, c: number, d: number) => (a === c ? `M${a} ${b}V${d}` : `M${a} ${b}C${a} ${(b + d) / 2} ${c} ${(b + d) / 2} ${c} ${d}`);
/** The point `t` along `vb(a, b, c, d)`. */
function along(a: number, b: number, c: number, d: number, t: number) {
  const u = 1 - t;
  const m = (b + d) / 2;
  return { x: a * u ** 3 + 3 * a * u * u * t + 3 * c * u * t * t + c * t ** 3, y: b * u ** 3 + 3 * m * u * u * t + 3 * m * u * t * t + d * t ** 3 };
}

/** The band a label pill gets when it can't sit on the middle of its edge. */
const TAG_BAND = 24;
const TAG_ROW = 22;
/** A check frame's caption on its top border, with its mark pill: Geist Mono 10.5 plus 7 px padding each side. */
const captionWidth = (row: GraphRow) => (row.roles.length > 1 ? 19 : 5) * 6.3 + 14 + (row.mark ? 64 : 0);

/** The band "+ Add a check step" takes under the last check step, and where its pill sits in it. */
const ADD_BAND = 30;
const ADD_AT = 32;

/** `add`: the flow is editable, so "+ Add a check step" gets its band. */
export function layout(rows: GraphRow[], width: number, add = false): Layout {
  const S = sizes(width);
  // The row the band goes under: the last check step, else the Dev.
  const lastCheck = rows.map((r) => r.kind).lastIndexOf("check");
  const under = lastCheck >= 0 ? lastCheck : rows.findIndex((r) => r.kind === "build");
  const start: Box = { x: S.spine, y: TOP + S.pill / 2, w: S.startW, h: S.pill };
  const edges: Edge[] = [];
  let bottom = TOP + S.pill;
  // Where the edges into the next row start, and whether they come out of a frame.
  let from = [{ x: S.spine, y: bottom }];
  let lastFrame: [number, number, number, number] | null = null;
  let afterDev = 0;
  let afterFrame = 0;
  const laid: LaidRow[] = rows.map((row, ri) => {
    const band = add && ri === under + 1 ? ADD_BAND : 0;
    if (row.kind === "check") {
      let y1 = bottom + (lastFrame ? S.between : S.into) + band;
      const n = row.roles.length;
      const inner = S.fx2 - S.fx1 - 2 * S.nm;
      const fit = (k: number) => (inner - (k - 1) * S.ng) / k;
      // Too many agents to sit side by side (a phone, 4 or more): the frame wraps them in even rows. One edge then goes
      // into the frame and one out of it, and each label is its node's line, since an edge can't reach a lower row.
      let cols = n;
      while (cols > 1 && fit(cols) < MIN_IN_FRAME) cols--;
      const lines = Math.ceil(n / cols);
      const per = Math.ceil(n / lines);
      const wrapped = lines > 1;
      const w = Math.min(MAX_IN_FRAME, fit(per));
      const stacked = w < 150;
      const h = stacked ? (wrapped && row.roles.some((r) => r.label) ? STACKED_LABEL : STACKED) : S.node;
      const pad = FRAME_TOP;
      const at = row.roles.map((_, i) => {
        const line = Math.floor(i / per);
        const inLine = Math.min(per, n - line * per);
        return { x: S.spine + ((i % per) - (inLine - 1) / 2) * (w + S.ng), line };
      });
      const tw = row.roles.map((r) => (r.label && !wrapped ? tagWidth(r.label) : 0));
      const clampX = (x: number, pw: number) => Math.min(Math.max(x, pw / 2 + 4), S.col - pw / 2 - 6);
      // Out of a frame into a frame: the edges meet halfway down the gap, then fan again.
      const srcAt = (top: number) => (lastFrame && from.length > 1 ? { x: S.spine, y: (lastFrame[3] + top) / 2 } : from[0]);
      // Label pills at the middle of their edges, in full words. When two would touch, or one would cover the frame's
      // caption, the gap grows and the pills sit in a band above the frame, over their nodes, in as many rows as keep
      // them apart.
      const src = srcAt(y1);
      const mid = at.map((a, i) => {
        const m = along(src.x, src.y, a.x, y1 + pad, 0.5);
        return { x: clampX(m.x, tw[i]), y: m.y };
      });
      const caption = { x1: S.fx1 + 14, x2: S.fx1 + 14 + captionWidth(row), y: y1 };
      const touch = (i: number, j: number) => Math.abs(mid[i].x - mid[j].x) < (tw[i] + tw[j]) / 2 + 4 && Math.abs(mid[i].y - mid[j].y) < 22;
      const covers = (i: number) => mid[i].x - tw[i] / 2 < caption.x2 + 4 && mid[i].x + tw[i] / 2 > caption.x1 - 4 && Math.abs(mid[i].y - caption.y) < 22;
      const tagIdx = tw.flatMap((t, i) => (t ? [i] : []));
      // A pill crossing the frame's top border goes to the band too.
      const crosses = (i: number) => mid[i].y + 9 + 2 > y1;
      const raised = tagIdx.some((i) => covers(i) || crosses(i) || tagIdx.some((j) => j > i && touch(i, j)));
      const bandRow: number[] = [];
      if (raised) {
        const placed: { x: number; w: number; k: number }[] = [];
        for (const i of tagIdx) {
          const x = clampX(at[i].x, tw[i]);
          let k = 0;
          while (placed.some((p) => p.k === k && Math.abs(p.x - x) < (p.w + tw[i]) / 2 + 4)) k++;
          placed.push({ x, w: tw[i], k });
          bandRow[i] = k;
        }
        y1 += TAG_BAND + TAG_ROW * Math.max(...placed.map((p) => p.k));
      }
      const y2 = y1 + pad + lines * h + (lines - 1) * S.ng + S.pad;
      const nodes: LaidNode[] = row.roles.map((r, i) => ({
        ...r,
        x: at[i].x,
        y: y1 + pad + at[i].line * (h + S.ng) + h / 2,
        w,
        h,
        stacked,
        bare: w < 90,
        tag: !tw[i] ? null : raised ? { x: clampX(at[i].x, tw[i]), y: y1 - 19 - TAG_ROW * bandRow[i], w: tw[i], h: 18 } : { ...mid[i], w: tw[i], h: 18 },
      }));
      if (wrapped) {
        for (const f of from) edges.push({ d: vb(f.x, f.y, S.spine, y1 - INTO_FRAME), arrow: true });
        from = [{ x: S.spine, y: y2 }];
      } else {
        const meet = lastFrame && from.length > 1 ? srcAt(y1) : null;
        if (meet) for (const f of from) edges.push({ d: vb(f.x, f.y, meet.x, meet.y), arrow: false });
        const into = meet ?? from[0];
        for (const nd of nodes) edges.push({ d: vb(into.x, into.y, nd.x, nd.y - h / 2), arrow: true });
        from = nodes.map((nd) => ({ x: nd.x, y: nd.y + h / 2 }));
      }
      lastFrame = [S.fx1, y1, S.fx2, y2];
      bottom = y2;
      afterFrame = y2;
      return { ...row, nodes, frame: lastFrame, wrapped };
    }
    const h = row.on ? S.node : S.ghost;
    const r = row.roles[0] ?? { role: "" };
    // The Design step's label, while it's on, gets a band so its pill clears the pill above and the node's mark.
    const designTag = row.kind === "design" && row.on && !!r.label;
    const top = bottom + (lastFrame ? S.out : S.gap) + band + (designTag ? TAG_BAND : 0);
    const nd: LaidNode = { ...r, x: S.spine, y: top + h / 2, w: S.single, h, stacked: false, bare: false, tag: null };
    for (const f of from) edges.push({ d: vb(f.x, f.y, nd.x, top), arrow: true });
    // The Design step's label, while it's on: plain words on the edge into it.
    if (designTag && r.label) nd.tag = { x: S.spine, y: (from[0].y + top) / 2, w: tagWidth(r.label), h: 18 };
    if (row.kind === "build") afterDev = top + h;
    from = [{ x: nd.x, y: top + h }];
    lastFrame = null;
    bottom = top + h;
    return { ...row, nodes: [nd], frame: null };
  });
  const endTop = bottom + (lastFrame ? S.out : S.gap) + (add && under === rows.length - 1 ? ADD_BAND : 0);
  const end: Box = { x: S.spine, y: endTop + S.pill / 2, w: S.endW, h: S.pill };
  for (const f of from) edges.push({ d: vb(f.x, f.y, end.x, endTop), arrow: true });

  // The fail loop: each check frame from its right side, the Code reviewer from its right side, up into the Dev.
  const dev = laid.find((r) => r.kind === "build")?.nodes[0];
  const joins = laid.flatMap((r) => (r.frame ? [{ x: r.frame[2], y: Math.round((r.frame[1] + r.frame[3]) / 2) }] : r.kind === "final_review" && r.on ? [{ x: r.nodes[0].x + r.nodes[0].w / 2, y: r.nodes[0].y }] : []));
  const loop: string[] = [];
  if (dev && joins.length) {
    const { col, r } = S;
    const [first, ...rest] = joins;
    loop.push(`M${first.x} ${first.y}H${col - r}A${r} ${r} 0 0 0 ${col} ${first.y - r}V${dev.y + r}A${r} ${r} 0 0 0 ${col - r} ${dev.y}H${dev.x + dev.w / 2 + 3}`);
    rest.forEach((j, i) => loop.push(`M${j.x} ${j.y}H${col - r}A${r} ${r} 0 0 0 ${col} ${j.y - r}V${joins[i].y}`));
  }
  const note = dev && joins.length && width >= 850 ? { x: S.col + 14, y: (dev.y + joins[0].y) / 2 - 30 } : null;
  return { width, height: end.y + S.pill / 2 + TOP, start, end, rows: laid, edges, loop, note, add: add ? { x: S.spine, y: (afterFrame || afterDev) + ADD_AT } : null };
}
