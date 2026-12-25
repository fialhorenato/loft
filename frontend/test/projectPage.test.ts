import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { activeProjects, byContributor, initial, monthOnly, projectDeliveries, projectHref, projectSettingsHref, PROJECT_SETTINGS_PAGES, resetDay, codeParts, shortPath } from "../src/lib/projectPage.ts";
import type { DeliverySummary } from "../src/lib/specViews.ts";
import type { GithubInfo, Repo, Task } from "../src/lib/api.ts";

const delivery = (d: Partial<DeliverySummary>): DeliverySummary =>
  ({ state: "running", started: true, under_way: true, agent_id: null, agent_name: null, pr: null, repo: "octo/harbor", spec: 205, spec_id: "", local: false, tickets: [], ...d }) as DeliverySummary;
const ticket = (number: number, state: string) => ({ number, title: `T${number}`, state, skipped: "" });
const task = (t: Partial<Task>) => ({ id: "t1", title: "Voice notes in chat", github: null, ...t }) as Task;

test("a project's links: its Project page and its Project settings' pages (Delivery first), its name encoded", () => {
  assert.equal(projectHref("harbor"), "/projects/harbor");
  assert.equal(projectSettingsHref("work/isa"), "/projects/work%2Fisa/settings/delivery");
  assert.equal(projectSettingsHref("harbor", "github"), "/projects/harbor/settings/github");
});

test("every project setting the server has sits on exactly one Project settings page", () => {
  const rust = readFileSync(new URL("../../backend/src/project_settings.rs", import.meta.url), "utf8");
  // Each Def's key, by the const it names.
  const consts = new Map([...rust.matchAll(/const (\w+): &str = "(\w+)";/g)].map((m) => [m[1], m[2]]));
  const keys = [...rust.matchAll(/Def \{\s*key: (\w+),/g)].map((m) => consts.get(m[1]));
  assert.equal(keys.length, 13, "the 13 settings of today");
  const placed = PROJECT_SETTINGS_PAGES.flatMap((p) => p.keys as readonly string[]);
  assert.deepEqual([...placed].sort(), [...keys].sort(), "each on one page, none twice, none missing");
  assert.deepEqual(PROJECT_SETTINGS_PAGES.map((p) => p.label), ["Delivery", "Reviewers & team", "GitHub", "Build & design"]);
});

test("a project's Deliveries are those the server says are under way (a ready one only while Loft follows its CI), by GitHub repo in any case or its plan kept in Loft, titled from their issue", () => {
  const all = [
    delivery({ repo: "Octo/Harbor", tickets: [ticket(1, "closed"), ticket(2, "started"), ticket(3, "ready")] }),
    delivery({ spec: 300, state: "planned", started: false, under_way: false }),
    delivery({ spec: 301, state: "merged", under_way: false }),
    delivery({ spec: 302, state: "settled", under_way: false }),
    delivery({ spec: 303, state: "ready", under_way: false }),
    delivery({ spec: 304, state: "ready", tickets: [ticket(5, "closed")] }),
    delivery({ repo: "octo/other", spec: 9 }),
    delivery({ repo: "loft:harbor", spec: 2, local: true, spec_id: "local-spec" }),
    delivery({ spec: 77, standalone: true }),
  ];
  const tasks = [
    task({ id: "spec-205", github: { repo: "octo/harbor", number: 205, url: "", state: "open", updated_at: "" } }),
    task({ id: "local-spec", title: "Offline mode" }),
  ];
  const got = projectDeliveries(all, { name: "harbor", github: "octo/harbor" }, tasks);
  assert.deepEqual(
    got.map((p) => [p.title, p.ref, p.issueId, p.done, p.total]),
    [
      ["Voice notes in chat", "spec #205", "spec-205", 1, 3],
      ["Spec #304", "spec #304", null, 1, 1],
      ["Offline mode", "spec #2", "local-spec", 0, 0],
      ["Ticket #77", "ticket #77", null, 0, 0],
    ],
  );
  assert.deepEqual(projectDeliveries(all, { name: "solo", github: null }, tasks), [], "a project off GitHub matches no GitHub Delivery");
});

test("Active projects: only those with a Delivery under way, an open PR, local changes or a commit in 7 days, latest first, at most 6", () => {
  const now = Date.UTC(2026, 11, 3, 12);
  const s = now / 1000;
  const day = 86400;
  const repo = (name: string, r: Partial<Repo> = {}, lastAt: number | null = s - 30 * day) =>
    ({ name, github: null, staged: 0, modified: 0, untracked: 0, last_commit: lastAt === null ? null : { timestamp: lastAt }, ...r }) as Repo;
  const pr = (updated: number) => ({ updated_at: new Date(updated * 1000).toISOString() });
  const gh = (pulls: { updated_at: string }[], error: string | null = null) => ({ pulls, error }) as GithubInfo;
  const repos = [
    repo("quiet"),
    repo("recent", {}, s - 2 * day),
    repo("old-commit", {}, s - 8 * day),
    repo("dirty", { modified: 3, untracked: 1 }, s - 40 * day),
    repo("pr-only", { github: "octo/pr-only" }, s - 60 * day),
    repo("delivery", { github: "Octo/Delivery" }, s - 50 * day),
    repo("local-plan", {}, null),
    repo("settled", { github: "octo/settled" }),
    repo("gh-failed", { github: "octo/gh-failed", staged: 1 }, s - 45 * day),
  ];
  const ghInfo = { "pr-only": gh([pr(s - 3600), pr(s - 9 * day)]), settled: gh([]), "gh-failed": gh([pr(s)], "rate limited") };
  const deliveries = [
    delivery({ repo: "octo/delivery" }),
    delivery({ repo: "octo/delivery", spec: 2 }),
    delivery({ repo: "loft:local-plan", local: true }),
    delivery({ repo: "octo/settled", state: "settled", under_way: false }),
    delivery({ repo: "octo/settled", spec: 4, state: "ready", under_way: false }),
    delivery({ repo: "octo/settled", spec: 3, state: "planned", started: false, under_way: false }),
  ];
  const got = activeProjects(repos, ghInfo, deliveries, now);
  assert.deepEqual(
    got.map((p) => p.name),
    ["pr-only", "recent", "dirty", "gh-failed", "delivery", "local-plan"],
  );
  assert.deepEqual(got[0], { name: "pr-only", deliveries: 0, prs: 2, changes: 0, at: s - 3600 }, "an open PR's update counts as activity");
  assert.deepEqual(got.find((p) => p.name === "dirty"), { name: "dirty", deliveries: 0, prs: null, changes: 4, at: s - 40 * day });
  assert.equal(got.find((p) => p.name === "gh-failed")?.prs, null, "GitHub couldn't be read: PRs unknown, not 0");
  assert.equal(got.find((p) => p.name === "delivery")?.deliveries, 2, "Deliveries match the GitHub repo in any case");
  assert.deepEqual(got.at(-1), { name: "local-plan", deliveries: 1, prs: null, changes: 0, at: null }, "no activity sorts last");
  assert.equal(activeProjects([...repos, repo("eighth", {}, s - 1)], ghInfo, deliveries, now).length, 6, "at most 6");
  assert.deepEqual(activeProjects([repo("quiet"), repo("old-commit", {}, s - 8 * day)], {}, [], now), [], "none active");
});

test("a contributor's commits match by login when both have one, else by name", () => {
  assert.ok(byContributor({ author: "Rosa", login: "Rosa-Lima" }, { name: "Rosa Lima", login: "rosa-lima" }));
  assert.ok(!byContributor({ author: "Rosa Lima", login: "someone" }, { name: "Rosa Lima", login: "rosa-lima" }));
  assert.ok(byContributor({ author: "Mara" }, { name: "Mara", login: "mara-v" }));
  assert.ok(!byContributor({ author: "Kenji" }, { name: "Mara", login: null }));
});

test("initials and the month name", () => {
  assert.deepEqual([initial("rosa-lima"), initial("  émile"), initial("_x"), initial("")], ["R", "É", "X", "?"]);
  assert.equal(monthOnly("2026-12"), "December");
  assert.equal(monthOnly("bad"), "bad");
});

test("a project's folder shows the home folder as ~", () => {
  assert.equal(shortPath("/Users/me/projects/harbor"), "~/projects/harbor");
  assert.equal(shortPath("/home/me/work/isa"), "~/work/isa");
  assert.equal(shortPath("C:/Users/me/projects/x"), "~/projects/x");
  assert.equal(shortPath("/Users/me"), "~");
  assert.equal(shortPath("/srv/projects/x"), "/srv/projects/x");
  assert.equal(shortPath("/Usersmith/x"), "/Usersmith/x");
});

test("the Actions minutes reset by day, and code spans in a why", () => {
  const now = new Date(2026, 11, 3, 13, 0);
  assert.equal(resetDay(new Date(2026, 11, 31, 21, 0).toISOString(), now), "resets Dec 31 (in 28 days)");
  assert.equal(resetDay(new Date(2026, 11, 4, 0, 0).toISOString(), now), "resets Dec 4 (tomorrow)");
  assert.equal(resetDay("nope", now), "");
  assert.deepEqual(codeParts("The project x has no `origin` remote."), ["The project x has no ", "origin", " remote."]);
});
