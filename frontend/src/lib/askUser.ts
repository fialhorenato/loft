/** An agent's `ask_user` question (`meta.question` on its message): the answers the chat shows as buttons under it. */

export type AskOption = { label: string; recommended: boolean };
export type AskQuestion = { options: AskOption[]; answered: boolean };

type Msg = { id: number; role: string; kind: string; content: string; meta?: Record<string, any> | null };

/** The message's `ask_user` question, or null when it has none. */
export function askQuestion(m: Pick<Msg, "meta">): AskQuestion | null {
  const q = m.meta?.question;
  if (!q || !Array.isArray(q.options)) return null;
  return { options: q.options.map((o: any) => ({ label: String(o?.label ?? ""), recommended: !!o?.recommended })), answered: !!q.answered };
}

/** For each question, the option the user picked: the label their next message says, tapped or typed the same.
 * A question answered with something else has no entry. As on the server, a message taken back out of the queue
 * (`cancelled`) or one for other agents (opening with @-mentions, `mentions_only`) isn't a reply. */
export function chosenAnswers(messages: Msg[]): Map<number, string> {
  const chosen = new Map<number, string>();
  let open: { id: number; options: AskOption[] }[] = [];
  for (const m of messages) {
    const q = askQuestion(m);
    if (q && m.role === "assistant") open.push({ id: m.id, options: q.options });
    else if (m.role === "user" && m.kind === "text" && !m.meta?.from_agent && !m.meta?.cancelled && !m.meta?.mentions_only && open.length) {
      const said = m.content.trim().toLowerCase();
      for (const o of open) {
        const pick = o.options.find((x) => x.label.trim().toLowerCase() === said);
        if (pick) chosen.set(o.id, pick.label);
      }
      open = [];
    }
  }
  return chosen;
}
