/** Where a chart tooltip or a help popover goes on screen: next to its anchor, inside the viewport. */

export interface Box {
  left: number;
  top: number;
  width: number;
  height: number;
}

/** How far left a menu opened at its anchor's left edge moves so it stays `margin` px inside the viewport's right
 *  edge, without passing its left one: 0 when it fits. */
export function menuShift(left: number, width: number, viewport: number, margin = 16): number {
  return Math.max(Math.min(0, viewport - margin - (left + width)), margin - left);
}

/**
 * The tooltip's fixed `left`/`top` for a mark at `anchor` (screen coordinates).
 * Centered above the mark `gap` px away, flipped below it when there's no room
 * above, and kept `margin` px inside the viewport's edges. `below`: under the
 * mark first, flipped above it when there's no room below.
 */
export function tipPosition(
  anchor: Box,
  tip: { width: number; height: number },
  viewport: { width: number; height: number },
  gap = 6,
  margin = 8,
  below = false,
): { left: number; top: number } {
  const clamp = (v: number, lo: number, hi: number) => Math.max(lo, Math.min(v, Math.max(lo, hi)));
  const left = clamp(anchor.left + anchor.width / 2 - tip.width / 2, margin, viewport.width - margin - tip.width);
  const over = anchor.top - gap - tip.height;
  const under = anchor.top + anchor.height + gap;
  const top = below ? (under + tip.height > viewport.height - margin && over >= margin ? over : under) : over < margin ? under : over;
  return { left, top: clamp(top, margin, viewport.height - margin - tip.height) };
}
