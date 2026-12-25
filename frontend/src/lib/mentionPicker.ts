import type { Agent } from "./api";
import { issuePickerOrder } from "./team.ts";

/** "@ho" at the end of the text: what's typed after the @, else undefined. */
export const atQuery = (text: string) => /(?:^|[\s([{"'])@([^\s@]*)$/.exec(text)?.[1];

export type MentionGroup = { title: string; agents: Agent[] };

/** Agents matching `query` (case-insensitive, at the start of the name or of one of its words): those working in `project` first, then the rest. */
export function mentionGroups(agents: Agent[], project: string, query: string): MentionGroup[] {
  const q = query.toLowerCase();
  const hit = (a: Agent) => a.name.toLowerCase().split(/\s+/).some((w) => w.startsWith(q));
  const ours = (a: Agent) => (project.trim() ? (a.projects?.length ? a.projects : [a.project.trim()]).includes(project.trim()) : !a.project.trim());
  const mine = agents.filter((a) => ours(a) && hit(a));
  const rest = agents.filter((a) => !ours(a) && hit(a));
  return [
    { title: project.trim() || "No project", agents: mine },
    { title: "Other agents", agents: rest },
  ].filter((g) => g.agents.length > 0);
}

/** Replaces the @… at the end of `text` with a mention of `agent`, in the form the backend resolves (the full name). */
export const insertMention = (text: string, agent: Agent) => text.replace(/@[^\s@]*$/, `@${agent.name} `);

/** The agents `text` @mentions, as the backend resolves them: longest name first, at the start of a word, ending at a word boundary (not "@Web Developer", not a path like "@qa/x"). */
export function mentionedIn(text: string, agents: Agent[]): Agent[] {
  const esc = (n: string) => n.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  let rest = text;
  const found: Agent[] = [];
  for (const a of [...agents].filter((a) => a.name.trim()).sort((x, y) => y.name.length - x.name.length)) {
    const re = new RegExp(`(?<=^|[\\s([{"'])@${esc(a.name)}(?![\\w-]|/|\\.\\w)`, "gi");
    if (re.test(rest)) found.push(a);
    rest = rest.replace(re, (m) => " ".repeat(m.length)); // a longer name has used its @ already
  }
  return agents.filter((a) => found.includes(a));
}

/** The Send to picker's groups: `mentionGroups` in `issuePickerOrder` (Devs first within each group, then by name). */
export const pickerGroups = (agents: Agent[], project: string, query: string) => mentionGroups(issuePickerOrder(agents, project), project, query);

/** The Send to picker's rows, in order: "Keep it as a note" (null), then the agents of `mentionGroups`. */
export const pickerChoices = (groups: MentionGroup[]): (Agent | null)[] => [null, ...groups.flatMap((g) => g.agents)];

/** The `title` of a link `linkMentions` made: the thread shows it as the agent's chip. */
export const MENTION_TITLE = "loft-mention";

/**
 * `text` (Markdown) with each @mention of a known agent, by `mentionedIn`'s rule, turned into a link to its chat
 * titled `MENTION_TITLE`. Code (``` or ~~~ fenced, even unclosed, inline or indented), existing links and any other
 * @text are left alone.
 */
export function linkMentions(text: string, agents: Agent[]): string {
  const esc = (n: string) => n.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const named = [...agents].filter((a) => a.name.trim()).sort((x, y) => y.name.length - x.name.length);
  return text
    .split(/(```[\s\S]*?(?:```|(?![\s\S]))|~~~[\s\S]*?(?:~~~|(?![\s\S]))|`[^`\n]*`|^(?: {4}|\t).*|\[[^\]\n]*\]\([^)\n]*\))/m)
    .map((part, i) => {
      if (i % 2 === 1) return part;
      const links: string[] = [];
      for (const a of named) {
        const re = new RegExp(`(?<=^|[\\s([{"'])@${esc(a.name)}(?![\\w-]|/|\\.\\w)`, "gi");
        part = part.replace(re, (m) => {
          links.push(`[${m.replace(/[[\]]/g, "\\$&")}](/agents/${encodeURIComponent(a.id)} "${MENTION_TITLE}")`);
          return `\u0000${links.length - 1}\u0000`; // a longer name has used its @ already
        });
      }
      return part.replace(/\u0000(\d+)\u0000/g, (_, n) => links[Number(n)]);
    })
    .join("");
}
