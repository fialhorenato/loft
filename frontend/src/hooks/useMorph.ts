import { useEffect, useRef, useState } from "react";

const DURATION = 250;

const reducedMotion = () => typeof window !== "undefined" && !!window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;

/** `from` eased toward `to` (ease-out), `k` of the way there (0..1). Rows or points `from` lacks start at 0. */
export function morphAt(from: number[][], to: number[][], k: number): number[][] {
  if (k >= 1) return to;
  const e = 1 - (1 - Math.max(0, k)) ** 3;
  return to.map((row, i) => row.map((v, j) => {
    const a = from[i]?.[j] ?? 0;
    return a + (v - a) * e;
  }));
}

/** A chart's values, morphing in 0.25s to new ones when they change (Days / Weeks, Runs / Cost); at once under reduced
 *  motion or when the series change. */
export function useMorph(target: number[][], seriesKey: string): number[][] {
  const [shown, setShown] = useState(target);
  const last = useRef({ values: target, json: JSON.stringify(target), seriesKey });
  const json = JSON.stringify(target);
  useEffect(() => {
    const from = last.current;
    if (from.json === json && from.seriesKey === seriesKey) return;
    if (reducedMotion() || from.seriesKey !== seriesKey) {
      last.current = { values: target, json, seriesKey };
      return setShown(target);
    }
    const start = performance.now();
    let id = 0;
    const step = (t: number) => {
      const values = morphAt(from.values, target, (t - start) / DURATION);
      last.current = { values, json: values === target ? json : "", seriesKey };
      setShown(values);
      if (values !== target) id = requestAnimationFrame(step);
    };
    id = requestAnimationFrame(step);
    return () => cancelAnimationFrame(id);
    // `json` stands for `target`: a new array with the same numbers doesn't morph.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [json, seriesKey]);
  return shown;
}
