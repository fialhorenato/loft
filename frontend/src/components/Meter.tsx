import { useEffect, useState } from "react";
import { cx } from "../lib/format";

/** A thin bar filled to `pct` (0–100) in `tone`, a background class such as `usageTone`'s. `grow` fills it from 0 on mount. */
export function Meter({ pct, tone, grow = false }: { pct: number; tone: string; grow?: boolean }) {
  const [shown, setShown] = useState(grow ? 0 : pct);
  useEffect(() => {
    if (!grow) return setShown(pct);
    const id = requestAnimationFrame(() => setShown(pct));
    return () => cancelAnimationFrame(id);
  }, [pct, grow]);
  return (
    <div className="h-1.5 overflow-hidden rounded-full bg-ink-700">
      <div className={cx("h-full rounded-full", grow && "transition-[width] duration-700 ease-out", tone)} style={{ width: `${Math.max(0, Math.min(100, shown))}%` }} />
    </div>
  );
}
