import type { ReactNode } from "react";
import { Link } from "react-router";
import { ArrowLeft } from "lucide-react";
import { cx } from "../lib/format";

/** A count beside a page's title, in mono; `warn` and `accent` tint the ones that ask for attention. */
export function Count({ tone, children }: { tone?: "warn" | "accent"; children: ReactNode }) {
  return <span className={cx("font-mono text-[11px] tracking-normal", tone === "warn" ? "text-warn" : tone === "accent" ? "text-accent" : "text-fg-3")}>{children}</span>;
}

/**
 * Every page's header: an optional back link, the title with its counts beside it, one line saying what the page holds,
 * and the page's actions on the right. When the text (at least 320px) and the actions don't fit on one row, the actions
 * drop under the text, left aligned, as they always do below 768px. The header keeps 20px under it (16px on a phone):
 * pages put no extra space between it and their content.
 */
export function PageHeader({ title, counts, subtitle, actions, back }: {
  title: ReactNode;
  counts?: ReactNode;
  subtitle: ReactNode;
  actions?: ReactNode;
  back?: { to: string; label: string };
}) {
  return (
    <header className="flex flex-wrap items-end gap-x-6 gap-y-2 pb-5 pt-7 max-md:pb-4 max-md:pt-5">
      {back && (
        <div className="basis-full">
          <Link to={back.to} className="inline-flex items-center gap-1.5 text-[12.5px] text-fg-3 hover:text-fg">
            <ArrowLeft className="size-3.5" aria-hidden /> {back.label}
          </Link>
        </div>
      )}
      <div className="min-w-0 flex-[1_1_320px] max-md:basis-full">
        <h1 className="flex flex-wrap items-baseline gap-x-2.5 gap-y-1 text-[20px] font-medium leading-[1.3] tracking-[-0.01em] [overflow-wrap:anywhere]">
          {title}
          {counts}
        </h1>
        <p className="mt-[3px] max-w-[68ch] text-[13px] text-fg-2">{subtitle}</p>
      </div>
      {actions && <div className="flex min-w-0 max-w-full flex-wrap items-center gap-2">{actions}</div>}
    </header>
  );
}
