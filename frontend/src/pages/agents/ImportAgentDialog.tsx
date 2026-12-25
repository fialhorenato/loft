import { useRef, useState } from "react";
import { FileUp, TriangleAlert, X } from "lucide-react";
import { api, roleLabel, type Agent } from "../../lib/api";
import { importPayload, MAX_AGENT_FILE, parseAgentFile, type AgentFile } from "../../lib/agentFile";
import { withTyped } from "../../lib/team";
import { PROJECTS_SUB } from "./Inspector";
import { GroupInput, ProjectsField } from "./ProjectsField";
import { Sticker } from "../../components/Sticker";
import { Dialog } from "../../components/Dialog";
import { ActionButton } from "../../components/ActionButton";
import { Callout, ErrorLine } from "../../components/Callout";
import { useAction } from "../../lib/useAction";

/**
 * Import agent: reads a `.loft-agent.json` file (agentFile.ts), shows what it holds, and creates a new agent from it in
 * the group and projects the user picks, through the New agent dialog's `POST /api/agents`. Nothing in it is run, but
 * the agent will act on its instructions: they are shown in full, and its schedule starts off.
 */
export function ImportAgentDialog({ agents, groups, projects, onClose, onCreated }: { agents: Agent[]; groups: string[]; projects: string[]; onClose: () => void; onCreated: (a: Agent) => void }) {
  const [file, setFile] = useState<AgentFile | null>(null);
  const [refused, setRefused] = useState<string | null>(null);
  // What reading the file changed: hidden characters removed, a long name cut.
  const [cleaned, setCleaned] = useState<string[]>([]);
  const [group, setGroup] = useState("");
  const [picked, setPicked] = useState<string[]>([]);
  const [typed, setTyped] = useState("");
  const creating = useAction();
  const picker = useRef<HTMLInputElement>(null);

  const read = async (f: File | undefined) => {
    if (!f) return;
    setFile(null);
    let r: ReturnType<typeof parseAgentFile>;
    try {
      r = parseAgentFile(f.size > MAX_AGENT_FILE ? "" : await f.text(), f.size);
    } catch {
      r = { error: "Loft couldn't read this file as an agent file." };
    }
    if ("error" in r) setRefused(r.error);
    else {
      setRefused(null);
      setFile(r.file);
      setCleaned(r.notes);
    }
  };
  const plan = file && importPayload(file, group, withTyped({ projects: picked }, typed).projects, agents.map((a) => a.name));
  const create = () => plan && creating.run(async () => onCreated(await api.createAgent(plan.payload)));

  return (
    <Dialog title="Import agent" size="xl" onClose={onClose}>
      <div className="flex items-start justify-between px-7 pt-7">
        <div>
          <div className="eyebrow">Import agent</div>
          <h2 className="mt-1.5 font-serif text-[34px] leading-none">From a Loft agent file.</h2>
        </div>
        <button className="btn-ghost" onClick={onClose} aria-label="Close"><X className="size-4" /></button>
      </div>

      <div className="space-y-5 px-7 py-6">
        <button className="btn text-[12.5px]" onClick={() => picker.current?.click()}>
          <FileUp className="size-3.5" /> {file ? "Choose another file" : "Choose a .loft-agent.json file"}
        </button>
        <input ref={picker} type="file" accept=".json,application/json" className="hidden" onChange={(e) => {
          read(e.target.files?.[0]);
          e.target.value = "";
        }} />
        <ErrorLine error={refused} />

        {file && plan && (
          <>
            <div className="flex items-center gap-4 rounded-2xl border border-line p-4">
              <Sticker avatar={file.avatar} size={56} lead={plan.payload.role === "lead"} />
              <div className="min-w-0">
                <div className="truncate text-[16px] text-fg">{plan.payload.name}</div>
                <div className="mt-0.5 font-mono text-[11.5px] text-fg-3">{roleLabel(plan.payload.role)} · {file.model}</div>
                {plan.payload.name !== file.name && <div className="mt-1 break-words text-[11.5px] text-fg-3">An agent is already named {file.name}: this one becomes {plan.payload.name}.</div>}
                {[...cleaned, ...plan.notes].map((n) => <div key={n} className="mt-1 break-words text-[11.5px] text-fg-3">{n}</div>)}
              </div>
            </div>
            <div className="space-y-1.5">
              <span className="eyebrow">Standing instructions and personality</span>
              <Callout tone="warn" icon={<TriangleAlert />}>It will act on these instructions on this Mac. Import only from someone you trust.</Callout>
              <div tabIndex={0} role="region" aria-label="Instructions" className="max-h-72 space-y-3 overflow-y-auto rounded-2xl border border-line px-4 py-3 text-[12.5px] leading-relaxed text-fg-2">
                <p className="whitespace-pre-wrap break-words">{file.prompt || "None."}</p>
                {file.personality && <p className="whitespace-pre-wrap break-words text-fg-3">{file.personality}</p>}
              </div>
            </div>
            <div className="space-y-2">
              <label className="block space-y-1.5">
                <span className="eyebrow">Group</span>
                <GroupInput value={group} groups={groups} onChange={setGroup} />
              </label>
              <div className="space-y-1.5">
                <span className="eyebrow">Projects</span>
                <span className="block text-[11.5px] text-fg-3">{PROJECTS_SUB}</span>
                <ProjectsField value={picked} projects={projects} adding={typed} onAdding={setTyped} onChange={setPicked} />
              </div>
            </div>
          </>
        )}
        <ErrorLine error={creating.error} />
      </div>

      <div className="flex items-center justify-between gap-3 border-t border-line bg-ink-950/40 px-7 py-4">
        <span className="min-w-0 text-[12px] text-fg-3">It starts with no memories and no permission rules.</span>
        <ActionButton className="shrink-0 whitespace-nowrap" pending={creating.busy} pendingLabel="Importing…" disabled={!plan} onClick={create}>Import agent</ActionButton>
      </div>
    </Dialog>
  );
}
