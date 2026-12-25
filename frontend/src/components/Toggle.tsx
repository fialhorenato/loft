import { useId } from "react";
import { cx } from "../lib/format";
import { HelpHint } from "./HelpHint";

/** A switch with its label and one short hint. `help` is the long version, behind a (?) next to the label (outside the
 * <label>, which names only the switch); `end` puts the switch on the right, as in a Settings row. The label and the
 * hint both toggle it; `disabled` while its value loads. */
export function Toggle({ on, onChange, label, hint, help, end, disabled }: { on: boolean; onChange: (v: boolean) => void; label: string; hint?: string; help?: string; end?: boolean; disabled?: boolean }) {
  const id = useId();
  const button = <Switch id={id} on={on} onChange={onChange} disabled={disabled} className="mt-0.5" aria-labelledby={`${id}-label`} aria-describedby={hint ? `${id}-hint` : undefined} />;
  return (
    <div className="flex w-full items-start gap-3">
      {!end && button}
      <div className="min-w-0 flex-1">
        <div className={cx("flex items-center gap-2", help && hint && "max-md:mb-1.5")}>
          <label id={`${id}-label`} htmlFor={id} className="cursor-pointer text-[13.5px] text-fg">{label}</label>
          {help && <HelpHint label={label}>{help}</HelpHint>}
        </div>
        {hint && <label id={`${id}-hint`} htmlFor={id} className="block cursor-pointer text-[11.5px] text-fg-3">{hint}</label>}
      </div>
      {end && button}
    </div>
  );
}

/** The bare switch, for a row that lays out its own label: name it with `aria-label` or `aria-labelledby`. */
export function Switch({ on, onChange, disabled, className, ...aria }: {
  on: boolean;
  onChange: (v: boolean) => void;
  disabled?: boolean;
  className?: string;
  id?: string;
  "aria-label"?: string;
  "aria-labelledby"?: string;
  "aria-describedby"?: string;
}) {
  return (
    <button type="button" role="switch" aria-checked={on} disabled={disabled} onClick={() => onChange(!on)} className={cx("flex h-5 w-9 shrink-0 items-center rounded-full p-0.5 transition-colors disabled:opacity-50", on ? "bg-accent" : "bg-ink-700", className)} {...aria}>
      <span className={cx("size-4 rounded-full bg-ink-950 transition-transform", on && "translate-x-4")} />
    </button>
  );
}
