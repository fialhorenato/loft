/**
 * Option chips on a grill question card: tapping one fills the answer field. A `multi_choice` question's answer is
 * the chosen options joined by ", ", and a tap adds or removes one; any other question's answer is the option alone.
 */
const SEP = ", ";

/** The answer split into its options and any other words typed between commas, in order. Options are matched
 * whole, longest first, so one with a comma in it stays one part. */
export function answerParts(answer: string, options: string[]): string[] {
  const longest = [...options].filter((o) => o.trim()).sort((a, b) => b.length - a.length);
  const out: string[] = [];
  let rest = answer.trim();
  while (rest) {
    const hit = longest.find((o) => rest === o || (rest.startsWith(o) && /^\s*,/.test(rest.slice(o.length))));
    const piece = hit ?? rest.split(",")[0];
    if (piece.trim()) out.push(piece.trim());
    rest = rest.slice(piece.length).replace(/^\s*,/, "").trim();
  }
  return out;
}

/** Whether the chip `option` shows as chosen in the answer typed so far. */
export function chipChosen(answer: string, option: string, kind: string, options: string[]): boolean {
  return kind === "multi_choice" ? answerParts(answer, options).includes(option) : answer.trim() === option;
}

/** The answer after tapping `option`: a single choice keeps only it, a multiple choice adds or removes it, and
 * tapping the chosen single option again clears the answer. */
export function tapChip(answer: string, option: string, kind: string, options: string[]): string {
  if (kind !== "multi_choice") return answer.trim() === option ? "" : option;
  const parts = answerParts(answer, options);
  return (parts.includes(option) ? parts.filter((p) => p !== option) : [...parts, option]).join(SEP);
}
