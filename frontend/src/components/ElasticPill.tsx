import { useLayoutEffect, useRef } from "react";
import { cx } from "../lib/format";
import { pillDelays, pillEdges, pillMode } from "../lib/elasticPill";

const ACTIVE = '[aria-current="page"], [aria-pressed="true"]';

/** The active pill of a `segmented` control (#612), shared by every one: the first child of its track (`relative`), under
 *  the tabs (`relative` too), in a layer over the track's padding box that keeps its rebound inside the rail (clipping
 *  the track itself would cut the tooltips hanging below it). The tabs are the track's `[data-tab]` elements; the active
 *  one is the one with `aria-current="page"` or `aria-pressed="true"`, or none. Switching tabs stretches it elastically
 *  (`.elastic-pill` in index.css); with no active tab it fades out, and back in on the next one. `className` sets its
 *  inset and fill. */
export function ElasticPill({ className }: { className: string }) {
  const ref = useRef<HTMLSpanElement>(null);
  const at = useRef<number | null | undefined>(undefined);

  // Every render: the tabs' aria state is the truth (a NavLink sets its own), so look for the active one each time.
  useLayoutEffect(() => {
    const pill = ref.current;
    if (!pill) return;
    const to = activeTab(pill);
    if (to === at.current) return;
    const from = at.current;
    at.current = to;
    place(pill, from ?? null, to, from === undefined);
  });

  // A resize (a narrow nav showing only icons, a tab appearing, fonts loading) moves it without animating.
  useLayoutEffect(() => {
    const pill = ref.current;
    const track = trackOf(pill);
    if (!pill || !track) return;
    const again = () => {
      const i = activeTab(pill);
      if (i !== null && i === at.current) place(pill, i, i, true);
    };
    // No ResizeObserver in the tests' jsdom.
    const ro = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(again);
    ro?.observe(track);
    window.addEventListener("resize", again);
    document.fonts?.ready.then(again).catch(() => {});
    return () => {
      ro?.disconnect();
      window.removeEventListener("resize", again);
    };
  }, []);

  return (
    <span aria-hidden className="pointer-events-none absolute inset-0 overflow-hidden rounded-full">
      <span ref={ref} className={cx("elastic-pill absolute rounded-full", className)} />
    </span>
  );
}

function trackOf(pill: HTMLElement | null): HTMLElement | null {
  return pill?.parentElement?.parentElement ?? null;
}

/** The index of the track's active tab, or null. */
function activeTab(pill: HTMLElement): number | null {
  const tabs = tabsOf(pill);
  const i = tabs.findIndex((t) => t.matches(ACTIVE));
  return i < 0 ? null : i;
}

function tabsOf(pill: HTMLElement): HTMLElement[] {
  return [...(trackOf(pill)?.querySelectorAll<HTMLElement>("[data-tab]") ?? [])];
}

/** Moves the pill from tab `from` to tab `to` (null: none), animating unless `still`. */
function place(pill: HTMLElement, from: number | null, to: number | null, still: boolean) {
  const mode = pillMode(from, to, still);
  pill.dataset.mode = mode;
  if (to === null) {
    pill.style.opacity = "0";
    return;
  }
  // The clip layer is the track's padding box, so the pill's edges are measured from it.
  const box = pill.parentElement!;
  const tab = tabsOf(pill)[to];
  const edges = pillEdges(box.getBoundingClientRect(), tab.getBoundingClientRect());
  if (mode === "move") {
    const d = pillDelays(from!, to);
    pill.style.setProperty("--pill-dl", `${d.left}ms`);
    pill.style.setProperty("--pill-dr", `${d.right}ms`);
  }
  pill.style.left = `${edges.left}px`;
  pill.style.right = `${edges.right}px`;
  pill.style.opacity = "1";
}
