import { useLayoutEffect, useState } from "react";

/** An element's width, kept up to date as it resizes: 0 until it's measured. `ref` is a callback ref, so it follows
 *  the element when it's swapped for another. */
export function useWidth<T extends HTMLElement>() {
  const [el, ref] = useState<T | null>(null);
  const [width, setWidth] = useState(0);
  useLayoutEffect(() => {
    if (!el) return;
    const measure = () => setWidth(el.clientWidth);
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, [el]);
  return { ref, width };
}
