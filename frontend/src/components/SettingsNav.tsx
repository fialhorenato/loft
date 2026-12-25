import { useLayoutEffect, useRef, type ReactNode } from "react";
import { NavLink, useLocation } from "react-router";
import type { LucideIcon } from "lucide-react";
import { cx } from "../lib/format";

/** The left list of a settings page's pages, the open one lit, and `footer` under it. Below 768px it becomes a row of
 *  pills that scrolls sideways, with the open one scrolled into view, and the footer hides. */
export function SettingsNav({ label, items, footer }: { label: string; items: { to: string; label: string; icon: LucideIcon }[]; footer?: ReactNode }) {
  const nav = useRef<HTMLElement>(null);
  const { pathname } = useLocation();
  useLayoutEffect(() => {
    if (window.innerWidth >= 768) return;
    nav.current?.querySelector('[aria-current="page"]')?.scrollIntoView?.({ block: "nearest", inline: "center" });
  }, [pathname]);
  return (
    <nav
      ref={nav}
      aria-label={label}
      className="flex md:grid md:sticky md:top-4 md:gap-0.5 max-md:-mx-4 max-md:gap-1 max-md:overflow-x-auto max-md:px-4 max-md:py-1.5 max-md:[scrollbar-width:none]"
    >
      {items.map(({ to, label, icon: Icon }) => (
        <NavLink
          key={to}
          to={to}
          className={({ isActive }) =>
            cx(
              "group flex items-center gap-2.5 rounded-xl px-2.5 py-2 text-[13px] transition-colors",
              "hit-44 max-md:shrink-0 max-md:whitespace-nowrap max-md:rounded-full max-md:border max-md:border-line max-md:px-3 max-md:py-1.5",
              isActive ? "bg-white/[0.08] text-fg" : "text-fg-2 hover:bg-white/[0.03] hover:text-fg",
            )
          }
        >
          <Icon className="size-4 shrink-0 text-fg-3 group-aria-[current=page]:text-fg" aria-hidden />
          {label}
        </NavLink>
      ))}
      {footer && <div className="mt-5 max-md:hidden">{footer}</div>}
    </nav>
  );
}
