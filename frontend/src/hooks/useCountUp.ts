import { useEffect, useState } from "react";

const DURATION = 700;

const reducedMotion = () => typeof window !== "undefined" && !!window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;

/** The count-up's value `elapsed` ms in, ease-out. The first frame's timestamp can come a few ms before the effect's
 *  `performance.now()`: a negative `elapsed` stays at 0 instead of going below it. */
export function countUpAt(target: number, elapsed: number, whole = true): number {
  const k = Math.max(0, Math.min(1, elapsed / DURATION));
  if (k === 1) return target;
  const v = target * (1 - (1 - k) ** 3);
  return whole ? Math.round(v) : v;
}

/** `target` counted up from 0 in 0.7s (ease-out), in whole numbers unless `whole` is false; at once under reduced motion. */
export function useCountUp(target: number | null, whole = true): number | null {
  const [shown, setShown] = useState<number | null>(target === null || reducedMotion() ? target : 0);
  useEffect(() => {
    if (target === null || reducedMotion()) return setShown(target);
    const start = performance.now();
    let id = 0;
    const step = (t: number) => {
      setShown(countUpAt(target, t - start, whole));
      if (t - start < DURATION) id = requestAnimationFrame(step);
    };
    id = requestAnimationFrame(step);
    return () => cancelAnimationFrame(id);
  }, [target, whole]);
  return shown;
}
