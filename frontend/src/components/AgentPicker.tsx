import { useEffect, useRef, useState } from "react";
import { ChevronDown, Search, X } from "lucide-react";
import { type Agent } from "../lib/api";
import { cx } from "../lib/format";
import { pickerChoices, pickerGroups } from "../lib/mentionPicker";
import { MentionMenu } from "./MentionMenu";
import { Sticker } from "./Sticker";

/**
 * Who a comment goes to when nobody is on the issue: "Keep it as a note" or an agent, picked from the @ menu's groups
 * (`project`'s agents first) with a search field. The picked agent shows as a chip; ✕ keeps it as a note again.
 */
export function AgentPicker({ agents, project, value, onChange }: { agents: Agent[]; project: string; value?: Agent; onChange: (a?: Agent) => void }) {
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const [index, setIndex] = useState(0);
  const root = useRef<HTMLDivElement>(null);
  const button = useRef<HTMLButtonElement>(null);
  const groups = pickerGroups(agents, project, query);
  const choices = pickerChoices(groups);
  const at = Math.min(index, choices.length - 1);

  useEffect(() => setIndex(0), [query]);
  useEffect(() => {
    if (!open) return;
    const away = (e: PointerEvent) => !root.current?.contains(e.target as Node) && setOpen(false);
    document.addEventListener("pointerdown", away);
    return () => document.removeEventListener("pointerdown", away);
  }, [open]);

  const close = () => {
    setOpen(false);
    setQuery("");
    button.current?.focus();
  };
  const pick = (a: Agent | null) => {
    onChange(a ?? undefined);
    close();
  };

  return (
    <div ref={root} className="relative">
      {value ? (
        <span className="chip inline-flex items-center gap-1.5 bg-ink-850 pr-1 text-[11px]">
          <button ref={button} type="button" onClick={() => setOpen((o) => !o)} className="inline-flex items-center gap-1.5" aria-haspopup="listbox" aria-expanded={open} aria-label={`Send to ${value.name}; change who gets it`}>
            <Sticker avatar={value.avatar} lead={value.role === "lead"} shared={!!value.shared_by} size={16} />
            Send to {value.name}
          </button>
          <button type="button" onClick={() => onChange(undefined)} className="rounded-full p-0.5 text-fg-3 hover:bg-white/[0.08] hover:text-fg" aria-label="Keep it as a note">
            <X className="size-3" />
          </button>
        </span>
      ) : (
        <button ref={button} type="button" onClick={() => setOpen((o) => !o)} className="chip inline-flex items-center gap-1 bg-ink-850 text-[11px]" aria-haspopup="listbox" aria-expanded={open} aria-label="Agent to send it to">
          Nobody: keep it as a note <ChevronDown className="size-3" />
        </button>
      )}
      {open && (
        <div className="absolute bottom-full left-0 z-20 mb-1 w-80 max-w-[calc(100vw-2rem)]">
          <div className="rounded-xl border border-line-strong bg-ink-850 shadow-xl">
            <label className="flex items-center gap-2 border-b border-line px-3 py-2">
              <Search className="size-3.5 shrink-0 text-fg-3" />
              <input
                autoFocus
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "ArrowDown" || e.key === "ArrowUp") {
                    e.preventDefault();
                    setIndex((i) => (Math.min(i, choices.length - 1) + (e.key === "ArrowDown" ? 1 : choices.length - 1)) % choices.length);
                  } else if (e.key === "Enter" && !e.nativeEvent.isComposing) {
                    e.preventDefault();
                    pick(choices[at]);
                  } else if (e.key === "Escape") {
                    e.preventDefault();
                    e.stopPropagation();
                    close();
                  }
                }}
                placeholder="Search agents"
                aria-label="Search agents"
                className="w-full bg-transparent text-[13px] outline-none placeholder:text-fg-3"
              />
            </label>
            <button
              type="button"
              role="option"
              aria-selected={at === 0}
              onMouseEnter={() => setIndex(0)}
              onClick={() => pick(null)}
              className={cx("flex w-full items-center gap-2.5 px-3 py-1.5 text-left text-[13px]", at === 0 && "bg-white/[0.06]")}
            >
              Keep it as a note <span className="truncate text-[12px] text-fg-3">no agent is told</span>
            </button>
          </div>
          {groups.length > 0 && (
            <div className="mt-1 [&>div]:mb-0">
              <MentionMenu groups={groups} index={at - 1} marks={{}} onHover={(n) => setIndex(n + 1)} onPick={pick} />
            </div>
          )}
        </div>
      )}
    </div>
  );
}
