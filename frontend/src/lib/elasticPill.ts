/** The `segmented` pill's elastic move (#612): the edge in front runs first, the one behind follows this much later. */
export const TRAIL_MS = 110;

/** The pill's `left` and `right`, in px from the edges of its clip layer (the track's padding box), to cover a tab. `box`
 *  and `tab` are client rects. */
export function pillEdges(box: { left: number; width: number }, tab: { left: number; width: number }): { left: number; right: number } {
  const left = tab.left - box.left;
  return { left, right: box.width - left - tab.width };
}

/** The delays of the pill's left and right edges, moving from tab `from` to tab `to`: going right, the left edge trails;
 *  going left, the right edge does. */
export function pillDelays(from: number, to: number): { left: number; right: number } {
  return to > from ? { left: TRAIL_MS, right: 0 } : { left: 0, right: TRAIL_MS };
}

/** How the pill gets to its new place: `still` jumps there (first render, a resize), `fade` fades in or out where it
 *  stands (no tab before, or none now), `move` stretches from the old tab to the new one. */
export function pillMode(from: number | null, to: number | null, resized: boolean): "still" | "fade" | "move" {
  if (resized) return "still";
  if (from === null || to === null) return "fade";
  return "move";
}
