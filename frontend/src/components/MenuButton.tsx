import { useEffect, useRef, useState, type ReactNode } from "react";
import { cx } from "../lib/format";

/** A toolbar button that opens a small panel of options under it (the Issues page's Filter and View). `set` is how many
 *  of its options differ from their default: the button then takes the "on" look and shows that count. The panel closes
 *  on a click outside or Escape (which hands focus back to the button). The panel hangs from the right edge of
 *  the nearest positioned parent (put the menus in a `relative` group on the page's right gutter); below 640px it spans
 *  the screen between the gutters. It never runs past the bottom of the screen: on a short one it scrolls. */
export function MenuButton({ label, icon, set, children }: { label: string; icon: ReactNode; set: number; children: ReactNode }) {
  const [open, setOpen] = useState(false);
  const [maxH, setMaxH] = useState<number>();
  const box = useRef<HTMLDivElement>(null);
  const btn = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (!open) return;
    const close = (e: MouseEvent) => !box.current?.contains(e.target as Node) && setOpen(false);
    const esc = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      if (box.current?.contains(document.activeElement)) btn.current?.focus();
      setOpen(false);
    };
    document.addEventListener("mousedown", close);
    document.addEventListener("keydown", esc);
    return () => {
      document.removeEventListener("mousedown", close);
      document.removeEventListener("keydown", esc);
    };
  }, [open]);
  const toggle = () => {
    // The room under the button (less the panel's 8px gap and a 16px margin), so the panel scrolls inside the screen.
    const r = btn.current?.getBoundingClientRect();
    setMaxH(r ? Math.max(120, window.innerHeight - r.bottom - 24) : undefined);
    setOpen(!open);
  };
  return (
    <div ref={box}>
      <button
        ref={btn}
        type="button"
        aria-haspopup="dialog"
        aria-expanded={open}
        aria-label={set ? `${label}, ${set} set` : label}
        onClick={toggle}
        className={cx("btn py-1 text-[12.5px]", set > 0 && "border-accent/40 text-accent")}
      >
        {icon} {label}
        {set > 0 && <span className="font-mono text-[11px]">{set}</span>}
      </button>
      {open && (
        <div role="dialog" aria-label={label} style={{ maxHeight: maxH }} className="absolute right-0 top-full z-50 mt-2 flex w-64 flex-col gap-0.5 overflow-y-auto overscroll-contain rounded-2xl border border-line-strong bg-ink-800/95 p-2 shadow-xl backdrop-blur max-sm:w-[calc(100vw-2rem)]">
          <h4 className="px-2.5 pb-1 pt-0.5 font-mono text-[10.5px] uppercase tracking-wider text-fg-3">{label}</h4>
          {children}
        </div>
      )}
    </div>
  );
}

/** A row in a MenuButton's panel: 44px tall on a phone, so every row is easy to hit. */
export const MENU_ROW = "flex shrink-0 items-center rounded-lg px-2.5 py-1.5 max-md:min-h-11";

/** A select in a MenuRow: all the same width, a long name ends in an ellipsis. */
export const MENU_SELECT = "chip w-36 truncate bg-ink-850 text-[12px]";

/** A row in a MenuButton's panel: the option's name, and its control on the right. */
export function MenuRow({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className={cx(MENU_ROW, "justify-between gap-2.5")}>
      <span className="text-[13.5px] text-fg">{label}</span>
      {children}
    </div>
  );
}
