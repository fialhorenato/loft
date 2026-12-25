import type { PullRequest } from "./api";
import { isOpen } from "./mergeability.ts";

/** A pull request a message names: by `#N`, `owner/repo#N` or its GitHub link. */
type Ref = { slug: string | null; number: number };

// `owner/repo#N` or `#N` starting a word, or a GitHub pull request link. Like the backend's tags (tags.rs).
const REF = /(?<![\w/#])(?:([\w.-]+\/[\w.-]+))?#(\d{1,9})(?![\w/]|\.\w)|https?:\/\/github\.com\/([\w.-]+\/[\w.-]+)\/pull\/(\d{1,9})/g;

// What may stand between two refs of one list: "a/b#1, #2", "a/b#1 and #2", "a/b#1, #2 & #3".
const LIST_GAP = /^(?:\s|,|&|\band\b|\bor\b)+$/i;

/**
 * The pull requests `text` names, in order and without repeats. Code isn't searched. A bare `#N` that continues a
 * list started by `owner/repo#M` is in that repo.
 */
export function parseRefs(text: string): Ref[] {
  const prose = text.replace(/```[\s\S]*?```|`[^`\n]*`/g, " ");
  const out: Ref[] = [];
  let prevEnd = 0;
  let prevSlug: string | null = null;
  for (const m of prose.matchAll(REF)) {
    const own = (m[1] ?? m[3])?.toLowerCase() ?? null;
    const slug: string | null = own ?? (prevSlug && LIST_GAP.test(prose.slice(prevEnd, m.index)) ? prevSlug : null);
    prevEnd = m.index + m[0].length;
    prevSlug = slug;
    const number = Number(m[2] ?? m[4]);
    if (!out.some((r) => r.slug === slug && r.number === number)) out.push({ slug, number });
  }
  return out;
}

/**
 * The tracked pull requests `text` names, in the order it names them. A bare `#N` (outside an `owner/repo#M` list) means the agent's `project`
 * (or the only tracked PR with that number when it has none). A PR tracked for several agents counts once,
 * as its most recently checked copy.
 */
export function namedPrs(text: string, project: string, prs: PullRequest[]): PullRequest[] {
  const repo = (p: PullRequest) => p.slug.split("/").pop() ?? "";
  const out: PullRequest[] = [];
  for (const r of parseRefs(text)) {
    let hits = prs.filter((p) => p.number === r.number && (r.slug ? p.slug.toLowerCase() === r.slug : !project || repo(p) === project));
    if (!r.slug && !project && new Set(hits.map((p) => p.slug)).size > 1) hits = [];
    const pr = hits.sort((a, b) => (b.checked_at ?? "").localeCompare(a.checked_at ?? ""))[0];
    if (pr && !out.some((p) => p.slug === pr.slug && p.number === pr.number)) out.push(pr);
  }
  return out;
}

/** A row of the merge-order card: the PR and, when it's stacked on another open PR of the list, that PR's number. */
export type MergeRow = { pr: PullRequest; after: number | null };

/**
 * The merge order of `prs` (as `namedPrs` returns them): open ones as named, a PR stacked on another right after it,
 * then merged and closed ones. A PR whose base branch is another listed open PR's head is stacked on it and waits for it.
 */
export function mergeOrder(prs: PullRequest[]): MergeRow[] {
  const open = prs.filter(isOpen);
  const baseOf = (pr: PullRequest) => open.find((o) => o !== pr && o.slug === pr.slug && !!o.head_ref && o.head_ref === pr.base_ref);
  const out: MergeRow[] = [];
  const add = (pr: PullRequest) => {
    if (out.some((r) => r.pr === pr)) return;
    out.push({ pr, after: baseOf(pr)?.number ?? null });
    for (const o of open) if (baseOf(o) === pr) add(o);
  };
  for (const pr of open) if (!baseOf(pr)) add(pr);
  for (const pr of open) add(pr); // PRs stacked on each other in a loop have no base to start from
  return [...out, ...prs.filter((pr) => !isOpen(pr)).map((pr) => ({ pr, after: null }))];
}

/** How a row names its PR: `#N` in the agent's project (or, without one, the first named PR's repo), else `owner/repo#N`. */
export function refLabel(pr: PullRequest, prs: PullRequest[], project: string): string {
  const repo = (p: PullRequest) => p.slug.split("/").pop() ?? "";
  const home = project || (prs[0] ? repo(prs[0]) : "");
  return repo(pr) === home ? `#${pr.number}` : `${pr.slug}#${pr.number}`;
}
