import { useEffect, useState, type ReactNode } from "react";
import { cx } from "../lib/format";

const AT = { top: "top-[68px]", bottom: "bottom-5", toast: "bottom-20" };

/** A pill floating over the page: the update banner at the top, the Settings save bar at the bottom, and toasts just
 *  above it, so a toast never hides behind the save bar. Only the pill takes clicks, not the strip around it. */
export function FloatingBar({ at, accent, role, children }: { at: keyof typeof AT; accent?: boolean; role?: string; children: ReactNode }) {
  return (
    <div role={role} className={cx("pointer-events-none fixed inset-x-0 z-50 flex justify-center px-4", AT[at])}>
      <div
        className={cx(
          "pointer-events-auto flex min-h-[42px] max-w-full animate-rise items-center gap-3 rounded-full border bg-ink-850/95 py-1.5 pl-4 pr-1.5 text-[13px] shadow-2xl backdrop-blur",
          accent ? "border-accent/30" : "border-line-strong",
        )}
      >
        {children}
      </div>
    </div>
  );
}

/** A toast's one action, like Undo. */
type ToastAction = { label: string; run: () => void };
type Toast = { text: string; action?: ToastAction };

const shown = new Set<(t: Toast | null) => void>();
const TOAST_MS = 2500;
/** A toast with an action stays longer, so there's time to reach it. */
const ACTION_MS = 6000;

/** Shows a short message at the bottom of the page for a moment, from anywhere, with an optional action like Undo.
 *  Needs a <Toaster/> on the page. */
export function toast(text: string, action?: ToastAction) {
  shown.forEach((f) => f({ text, action }));
}

/** Hides the toast showing, if any: its action no longer applies. */
export function clearToast() {
  shown.forEach((f) => f(null));
}

export function Toaster() {
  const [t, setT] = useState<Toast | null>(null);
  useEffect(() => {
    shown.add(setT);
    return () => void shown.delete(setT);
  }, []);
  useEffect(() => {
    if (!t) return;
    const timer = setTimeout(() => setT(null), t.action ? ACTION_MS : TOAST_MS);
    return () => clearTimeout(timer);
  }, [t]);
  if (!t) return null;
  return (
    <FloatingBar at="toast" role="status">
      <span className={cx("text-fg-2", !t.action && "pr-2.5")}>{t.text}</span>
      {t.action && (
        <button
          type="button"
          className="btn"
          onClick={() => {
            setT(null);
            t.action!.run();
          }}
        >
          {t.action.label}
        </button>
      )}
    </FloatingBar>
  );
}
