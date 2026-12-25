import { useEffect, useId, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { CircleHelp } from "lucide-react";
import { tipPosition } from "../lib/tipPosition";

/** A (?) button that opens a popover with the long version of a hint. The popover is drawn on `document.body`, so no
 * card below covers it: under the button, above it when there's no room below, kept on screen. Closed by a tap
 * elsewhere, Esc, Tab away or its button scrolling off screen. While open, the button is described by it, so a screen
 * reader reads it right after the (?), not where it sits at the end of the page. */
export function HelpHint({ label, children }: { label: string; children: ReactNode }) {
  const [open, setOpen] = useState(false);
  const root = useRef<HTMLSpanElement>(null);
  const button = useRef<HTMLButtonElement>(null);
  const pop = useRef<HTMLSpanElement>(null);
  const [pos, setPos] = useState<{ left: number; top: number } | null>(null);
  const popover = useId();
  useLayoutEffect(() => {
    if (!open) return;
    const place = () => {
      if (!button.current || !pop.current) return;
      const b = button.current.getBoundingClientRect();
      if (b.bottom < 0 || b.top > window.innerHeight) return setOpen(false);
      const size = { width: pop.current.offsetWidth, height: pop.current.offsetHeight };
      setPos(tipPosition(b, size, { width: window.innerWidth, height: window.innerHeight }, 8, 8, true));
    };
    place();
    window.addEventListener("scroll", place, true);
    window.addEventListener("resize", place);
    return () => {
      window.removeEventListener("scroll", place, true);
      window.removeEventListener("resize", place);
    };
  }, [open]);
  useEffect(() => {
    if (!open) return;
    const away = (e: PointerEvent) => !root.current?.contains(e.target as Node) && !pop.current?.contains(e.target as Node) && setOpen(false);
    const esc = (e: KeyboardEvent) => e.key === "Escape" && setOpen(false);
    document.addEventListener("pointerdown", away);
    document.addEventListener("keydown", esc);
    return () => {
      document.removeEventListener("pointerdown", away);
      document.removeEventListener("keydown", esc);
    };
  }, [open]);
  return (
    // The popover is outside this span (portalled) but still a React child, so its focusout comes here too.
    <span ref={root} onBlur={(e) => ![root.current, pop.current].some((el) => el?.contains(e.relatedTarget as Node | null)) && setOpen(false)}>
      {/* On a phone it takes a 32px slot, so its 44px hit area reaches only 6px past it: label rows keep that gap. */}
      <button
        ref={button}
        type="button"
        aria-label={`More about ${label}`}
        aria-expanded={open}
        aria-controls={open ? popover : undefined}
        aria-describedby={open ? popover : undefined}
        className="hit-44 -m-1.5 max-md:m-[3px] rounded-full p-1.5 text-fg-3 hover:text-fg focus-visible:outline-2 focus-visible:outline-accent"
        onClick={() => setOpen((o) => !o)}
      >
        <CircleHelp className="size-3.5" />
      </button>
      {open && createPortal(
        <span
          ref={pop}
          id={popover}
          // Focusable, so a press on its text moves focus into it rather than to the body, which would close it.
          tabIndex={-1}
          className="fixed z-[100] w-max outline-none max-w-[min(24rem,calc(100vw-16px))] rounded-xl border border-line-strong bg-ink-850 px-3 py-2 text-[12px] font-normal normal-case leading-relaxed tracking-normal text-fg-2 shadow-xl"
          style={pos ?? { left: 0, top: 0, visibility: "hidden" }}
        >
          {children}
        </span>,
        document.body,
      )}
    </span>
  );
}
