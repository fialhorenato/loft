import { useCopied } from "../lib/useCopied";

/** A button that copies `text` and reads "Copied" for a moment. */
export function CopyButton({ text, label, className, disabled }: { text: string; label: string; className: string; disabled?: boolean }) {
  const [copied, copy] = useCopied();
  return (
    <button type="button" className={className} disabled={disabled} onClick={() => copy(text).catch(() => {})}>
      {copied ? "Copied" : label}
    </button>
  );
}
