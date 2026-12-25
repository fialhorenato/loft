import { test } from "node:test";
import assert from "node:assert/strict";
import { atQuery, insertMention, linkMentions, MENTION_TITLE, mentionedIn, mentionGroups, pickerChoices, pickerGroups } from "../src/lib/mentionPicker.ts";

const a = (name: string, project: string) => ({ id: name.toLowerCase().replace(/\s/g, "-"), name, project }) as never;
const team = [a("Loft Dev", "loft"), a("Loft Dev 2", "loft"), a("Loft QA", "loft"), a("Web Dev", "shop"), a("Planner", "")];
const names = (q: string, project = "loft") => mentionGroups(team, project, q).map((g) => [g.title, g.agents.map((x) => x.name)]);

test("the project's agents come first under its name, the rest under Other agents", () => {
  assert.deepEqual(names(""), [["loft", ["Loft Dev", "Loft Dev 2", "Loft QA"]], ["Other agents", ["Web Dev", "Planner"]]]);
});

test("typing after the @ filters by the start of the name or of a word in it, across both groups", () => {
  assert.deepEqual(names("de"), [["loft", ["Loft Dev", "Loft Dev 2"]], ["Other agents", ["Web Dev"]]]);
  assert.deepEqual(names("QA"), [["loft", ["Loft QA"]]]);
  assert.deepEqual(names("zzz"), []);
});

test("an empty group is left out, and a project-less issue still lists everyone", () => {
  assert.deepEqual(names("pl", "loft"), [["Other agents", ["Planner"]]]);
  assert.deepEqual(names("w", "").map((g) => g[0]), ["Other agents"]);
});

test("an issue's project lists every agent working in it first, whatever its main project", () => {
  const web = { id: "web", name: "Web", project: "b2c", projects: ["b2c", "b2b"] } as never;
  assert.deepEqual(mentionGroups([...team, web], "b2b", "").map((g) => [g.title, g.agents.map((x) => x.name)]), [
    ["b2b", ["Web"]],
    ["Other agents", ["Loft Dev", "Loft Dev 2", "Loft QA", "Web Dev", "Planner"]],
  ]);
});

test("the @ query is read at the end of the text, at the start of a word only", () => {
  assert.equal(atQuery("ask @Lo"), "Lo");
  assert.equal(atQuery("@"), "");
  assert.equal(atQuery("(@we"), "we");
  assert.equal(atQuery("mail me@x"), undefined);
  assert.equal(atQuery("@Loft Dev now"), undefined);
});

test("picking inserts the full name the backend resolves, replacing what was typed", () => {
  assert.equal(insertMention("please @Lo", team[0]), "please @Loft Dev ");
  assert.equal(insertMention("@", team[3]), "@Web Dev ");
});

test("a mention counts only where the backend resolves it", () => {
  const who = (text: string) => mentionedIn(text, team).map((x: { name: string }) => x.name);
  assert.deepEqual(who("ping @loft dev, please"), ["Loft Dev"]);
  assert.deepEqual(who("@Loft Dev 2 and @Web Dev."), ["Loft Dev 2", "Web Dev"], "the longer name uses its @ up, Loft Dev is not also told");
  assert.deepEqual(who("@Web Developer"), []);
  assert.deepEqual(who("see @Web Dev/notes.md"), []);
  assert.deepEqual(who("mail me@Planner"), []);
});

test("the Send to picker offers keeping it as a note first, then the issue's project's agents, then the rest", () => {
  assert.deepEqual(pickerChoices(mentionGroups(team, "loft", "")).map((x) => x?.name ?? "note"), ["note", "Loft Dev", "Loft Dev 2", "Loft QA", "Web Dev", "Planner"]);
  assert.deepEqual(pickerChoices(mentionGroups(team, "shop", "")).map((x) => x?.name ?? "note"), ["note", "Web Dev", "Loft Dev", "Loft Dev 2", "Loft QA", "Planner"]);
  assert.deepEqual(pickerChoices(mentionGroups(team, "loft", "qa")).map((x) => x?.name ?? "note"), ["note", "Loft QA"]);
});

test("a known agent's @mention in the thread becomes a link to its chat; other @text stays as it is", () => {
  const link = (name: string, id: string) => `[@${name}](/agents/${id} "${MENTION_TITLE}")`;
  assert.equal(linkMentions("@Loft Dev 2 and @loft qa, see this", team), `${link("Loft Dev 2", "loft-dev-2")} and ${link("loft qa", "loft-qa")}, see this`);
  assert.equal(linkMentions("ask @Loft Dev.", team), `ask ${link("Loft Dev", "loft-dev")}.`);
  assert.equal(linkMentions("@Nobody, @Web Developer, a@Planner, @Planner/x and me@x.com", team), "@Nobody, @Web Developer, a@Planner, @Planner/x and me@x.com");
});

test("an @mention in code stays code", () => {
  assert.equal(linkMentions("run `@Planner` and\n```\n@Planner\n```\n", team), "run `@Planner` and\n```\n@Planner\n```\n");
});

test("a mention in a fence that's ~~~, unclosed or indented stays code", () => {
  for (const code of ["~~~\n@Planner\n~~~\n", "see\n```\n@Planner and the rest, cut short", "like this:\n\n    @Planner run\n\tand @Planner\n"]) {
    assert.equal(linkMentions(code, team), code);
  }
  assert.ok(linkMentions("~~~\n@Planner\n~~~\nthen @Planner", team).endsWith(`then [@Planner](/agents/planner "${MENTION_TITLE}")`));
});

test("a mention that's already a link's text is left as that link", () => {
  for (const md of ["[@Loft Dev](http://x.com)", "see [ask @Planner](https://x.com/a) now"]) assert.equal(linkMentions(md, team), md);
});

test("the Send to picker lists Devs first within each group, then by name", () => {
  const r = (name: string, project: string, role: string) => ({ ...(a(name, project) as object), role }) as never;
  const crew = [r("Ann QA", "loft", "qa"), r("Zed Dev", "loft", "dev"), r("Bob Lead", "shop", "lead"), r("Yan Dev", "shop", "dev")];
  assert.deepEqual(pickerChoices(pickerGroups(crew, "loft", "")).map((x) => x?.name ?? "note"), ["note", "Zed Dev", "Ann QA", "Yan Dev", "Bob Lead"]);
});
