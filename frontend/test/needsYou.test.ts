import { test } from "node:test";
import assert from "node:assert/strict";
import { answerBody, badgeText, beingLookedAt, badgeTitle, buttonCount, clearAll, clearTitle, closeTarget, escCloses, freshAfter, headline, iconAction, idsChanged, itemView, reloadsOn, kindTag, placeOf, shortTitle, unseenIds, urgencyOf, type NeedsYouItem } from "../src/lib/needsYou.ts";

const HOST = "mac.tail1234.ts.net";

const item = (over: Partial<NeedsYouItem>): NeedsYouItem => ({
  id: "x", type: "question", urgency: 2, agent: null, task_id: null, title: "T", reason: "R", text: "", created_at: "2026-11-11T10:00:00Z",
  age_seconds: 0, links: [], actions: [], project: null, ...over,
});

const stalled = item({
  id: "stalled:o/r:380:2026-11-11T10:00:00Z",
  type: "delivery_stalled",
  agent: { id: "dev1", name: "Loft Dev" },
  task_id: "spec-task",
  reason: "Loft Dev asks: Keep the old route?",
  links: [{ label: "Issue", path: "/issues/spec-task" }],
  actions: [
    { kind: "resume", label: "Resume", method: "POST", path: "/api/deliveries/resume", body: { repo: "o/r", spec: 380 } },
    { kind: "answer", label: "Reply", method: "POST", path: "/api/agents/dev1/messages", body: { text: "" } },
    { kind: "open", label: "Open chat", target: { screen: "chat", agent_id: "dev1" } },
    { kind: "open", label: "Open issue", target: { screen: "task", task_id: "spec-task" } },
    { kind: "dismiss", label: "Dismiss", method: "POST", path: "/api/needs-you/stalled%3Ao/dismiss", body: {} },
  ],
});

test("a stalled Delivery with a question leads to the agent's chat and the Delivery card, with Resume, Reply and Dismiss", () => {
  const v = itemView(stalled, HOST);
  assert.deepEqual(v.open, [
    { label: "Open chat", place: { to: "/agents/dev1" } },
    { label: "Open issue", place: { to: "/issues/spec-task" } },
  ], "the issue link goes to the same place as Open issue, so it shows once");
  assert.deepEqual(v.calls.map((a) => a.kind), ["resume"]);
  assert.equal(v.answer?.path, "/api/agents/dev1/messages");
  assert.equal(v.dismiss?.label, "Dismiss");
  assert.deepEqual(answerBody(v.answer!, "Drop it"), { text: "Drop it" });
});

test("a permission for a command shows the command in the open, not behind Details", () => {
  const probe = item({ type: "permission", title: "Dev wants to use Probe", reason: "Dev wants Loft to run this command…", text: "$ gh pr checks 12 --json state", command: "gh pr checks 12 --json state" });
  assert.equal(itemView(probe, HOST).command, "gh pr checks 12 --json state");
  assert.equal(itemView(item({ type: "permission", text: "$ ls\nfrom an older Loft" }), HOST).command, null, "only the command field is a command");
  assert.equal(itemView(item({ type: "question", text: "$ 5 for lunch?", command: "x" }), HOST).command, null);
});

test("a permission sends its decisions; Allow, Always allow and Deny keep their bodies", () => {
  const v = itemView(item({
    type: "permission",
    actions: [
      { kind: "approve", label: "Allow once", method: "POST", path: "/api/permissions/p1", body: { decision: "allow_once" } },
      { kind: "approve_always", label: "Always allow", method: "POST", path: "/api/permissions/p1", body: { decision: "allow_always", rule: "Bash(x)" } },
      { kind: "deny", label: "Deny", method: "POST", path: "/api/permissions/p1", body: { decision: "deny" } },
      { kind: "open", label: "Open chat", target: { screen: "chat", agent_id: "a1" } },
    ],
  }), HOST);
  assert.deepEqual(v.calls.map((a) => a.body?.decision), ["allow_once", "allow_always", "deny"]);
  assert.equal(v.answer, null);
  assert.equal(v.dismiss, null, "a permission can't be dismissed");
});

test("Loft's own pages on this Mac open here; GitHub and Screen Sharing open outside", () => {
  assert.deepEqual(placeOf({ url: `http://${HOST}:7420/settings#push` }, HOST), { to: "/settings#push" });
  assert.deepEqual(placeOf({ url: "https://github.com/o/r/pull/7" }, HOST), { href: "https://github.com/o/r/pull/7" });
  assert.deepEqual(placeOf({ url: `vnc://${HOST}` }, HOST), { href: `vnc://${HOST}` });
  assert.deepEqual(placeOf({ url: `http://${HOST}:7420/settings#push` }, "localhost"), { href: `http://${HOST}:7420/settings#push` }, "from another host name it opens in a tab");
  assert.deepEqual(placeOf({ screen: "needs_you" }, HOST), { to: "/needs-you" });
  assert.equal(placeOf({ screen: "somewhere_new" }, HOST), null, "an unknown screen is left out");
});

test("a Delivery with no issue to open doesn't link to Needs you from Needs you", () => {
  const v = itemView(item({ type: "delivery_stalled", actions: [{ kind: "open", label: "Open Needs you", target: { screen: "needs_you" } }] }), HOST);
  assert.deepEqual(v.open, []);
});

test("push off points at Settings → Push", () => {
  const v = itemView(item({
    type: "push_off", urgency: 1,
    links: [{ label: "Settings → Push notifications", path: "/settings#push" }],
    actions: [
      { kind: "open", label: "Open Settings", target: { url: `http://${HOST}:7420/settings#push` } },
      { kind: "dismiss", label: "Dismiss", method: "POST", path: "/api/needs-you/push_off/dismiss", body: {} },
    ],
  }), HOST);
  assert.deepEqual(v.open, [{ label: "Open Settings", place: { to: "/settings#push" } }]);
});

test("urgency in words", () => {
  assert.deepEqual([3, 2, 1, 0].map((u) => urgencyOf(u).label), ["Blocks an agent", "Needs you", "Worth a look", "To review"]);
});

test("the counter counts what hasn't been seen, and every pending permission even once seen", () => {
  assert.equal(buttonCount([item({ id: "a", seen: true }), item({ id: "b", seen: true })]), 0, "all seen: no counter");
  assert.equal(buttonCount([item({ id: "a", seen: false }), item({ id: "b", seen: true })]), 1);
  // A permission blocks an agent until it's answered: seen or not, it counts, and only once.
  const perm = (id: string, seen: boolean) => item({ id: `permission:${id}`, type: "permission", seen });
  assert.equal(buttonCount([perm("p1", true), perm("p2", false), item({ id: "q", seen: false }), item({ id: "r", seen: true })]), 3);
});

test("the counter's number and title", () => {
  assert.deepEqual([0, 1, 99, 100].map(badgeText), ["", "1", "99", "99+"]);
  assert.equal(badgeTitle(0), "Nothing needs you");
  assert.equal(badgeTitle(1), "1 thing needs you");
  assert.equal(badgeTitle(3), "3 things need you");
});

test("opening the list marks what it shows unseen as seen, and keeps it new for this visit", () => {
  const list = [item({ id: "a", seen: true }), item({ id: "b", seen: false }), item({ id: "c" })];
  assert.deepEqual(unseenIds(list), ["b", "c"]);
  let fresh = freshAfter(new Set(), list);
  assert.deepEqual([...fresh], ["b", "c"]);
  // Reloaded after they were marked: still new here; a new item joins; one that left the list drops out.
  fresh = freshAfter(fresh, [item({ id: "a", seen: true }), item({ id: "b", seen: true }), item({ id: "d", seen: false })]);
  assert.deepEqual([...fresh].sort(), ["b", "d"]);
});

test("items are marked seen only while the tab is visible and its window has focus", () => {
  const doc = (visibilityState: string, focus: boolean) => ({ visibilityState, hasFocus: () => focus });
  assert.equal(beingLookedAt(doc("visible", true)), true);
  assert.equal(beingLookedAt(doc("visible", false)), false, "a visible tab in a window behind another app");
  assert.equal(beingLookedAt(doc("hidden", true)), false);
  assert.equal(beingLookedAt(doc("hidden", false)), false);
});

test("the header says how many are new and how many in all", () => {
  assert.equal(headline(12, 2), "2 new · 12 in all");
  assert.equal(headline(12, 0), "12 waiting, none new");
  assert.equal(headline(0, 0), "");
});

test("each item that can go has a Done check; ones that need an answer don't", () => {
  const done = { kind: "dismiss", label: "Done", method: "POST", path: "/api/needs-you/task%3At1%3Afailed/dismiss", body: {} };
  assert.deepEqual(itemView(item({ type: "task_failed", actions: [done] }), HOST).dismiss, done);
  const perm = itemView(item({ type: "permission", urgency: 3, actions: [{ kind: "approve", label: "Allow once", method: "POST", path: "/api/permissions/p1", body: {} }] }), HOST);
  assert.equal(perm.dismiss, null);
  assert.deepEqual(perm.calls.map((a) => a.label), ["Allow once"]);
});

test("the page reloads only when the ids change", () => {
  assert.equal(idsChanged(["a", "b"], ["a", "b"]), false);
  assert.equal(idsChanged(["a", "b"], ["b", "a"]), true);
  assert.equal(idsChanged(["a"], ["a", "c"]), true);
});

test("a LoftFlow proposal on the page reloads it on any event: its Now changes in place, with the same id", () => {
  assert.equal(reloadsOn(["a", "b"], ["a", "b"]), false);
  assert.equal(reloadsOn(["a", "b"], ["a"]), true);
  assert.equal(reloadsOn(["loftflow:7", "a"], ["loftflow:7", "a"]), true);
});

test("the icon opens Needs you from any page and closes it while it's open", () => {
  for (const p of ["/", "/agents/dev1", "/issues", "/needs-you/x"]) assert.equal(iconAction(p), "open", p);
  assert.equal(iconAction("/needs-you"), "close");
});

test("closing (icon, X or Esc) goes back to the page Needs you was opened from, or home when it was opened by its URL", () => {
  assert.equal(closeTarget("k3x9f2"), "back");
  assert.equal(closeTarget("default"), "/");
});

test("Esc closes Needs you, but not while typing an answer, composing, or with a dialog over it", () => {
  const esc = { key: "Escape", defaultPrevented: false, isComposing: false, typing: false, dialogOpen: false };
  assert.equal(escCloses(esc), true);
  assert.equal(escCloses({ ...esc, typing: true }), false);
  assert.equal(escCloses({ ...esc, isComposing: true }), false);
  assert.equal(escCloses({ ...esc, defaultPrevented: true }), false);
  assert.equal(escCloses({ ...esc, dialogOpen: true }), false);
  assert.equal(escCloses({ ...esc, key: "Enter" }), false);
});

test("Clear all counts the items with Done, and says how many asks stay", () => {
  const done = { kind: "dismiss", label: "Done", method: "POST", path: "/api/needs-you/x/dismiss" } as NeedsYouItem["actions"][number];
  const withDone = item({ actions: [done] });
  const a = { ...withDone, id: "a" }, b = { ...withDone, id: "b" };
  assert.deepEqual(clearAll([a, b]), { ids: ["a", "b"], clear: 2, stay: 0 });
  assert.deepEqual(clearAll([a, item({ id: "ask" })]).ids, ["a"], "the call names only what has Done");
  assert.equal(clearAll([withDone, item({}), item({})]).stay, 2);
  assert.equal(clearAll([item({})]).clear, 0, "hidden: nothing to clear");
  assert.equal(clearAll([]).clear, 0);
});

test("Clear all's confirm keeps the ids it opened with, whatever arrives after", () => {
  const withDone = (id: string) => item({ id, actions: [{ kind: "dismiss", label: "Done", method: "POST", path: "/x" } as NeedsYouItem["actions"][number]] });
  const list = [withDone("a"), withDone("b")];
  const opened = clearAll(list).ids; // what the page keeps while the dialog is open
  list.push(withDone("late"));
  assert.deepEqual(opened, ["a", "b"], "the late item isn't in the snapshot");
  assert.deepEqual(clearAll(list).ids, ["a", "b", "late"]);
  assert.equal(clearTitle(opened.length), "Mark 2 items done?");
  assert.equal(clearTitle(1), "Mark 1 item done?");
});

test("each kind of item gets a tag in its colour", () => {
  assert.deepEqual(kindTag("task_blocked"), { label: "Blocked", tone: "bad" });
  assert.deepEqual(kindTag("question"), { label: "Question", tone: "warn" });
  assert.deepEqual(kindTag("permission"), { label: "Permission", tone: "warn" });
  assert.deepEqual(kindTag("pr_workflows"), { label: "CI warning", tone: "warn" });
  assert.deepEqual(kindTag("pr_review"), { label: "Review", tone: "info" });
  assert.equal(kindTag("something_new").label, "Heads-up", "every item still has a tag");
});

test("a PR title drops the owner, keeps the full name for the tooltip, and the meta line doesn't repeat the project", () => {
  assert.deepEqual(shortTitle("dineouticeland/api#1865: Multi experiences (#1836)", "api"), {
    text: "api#1865: Multi experiences (#1836)",
    full: "dineouticeland/api#1865: Multi experiences (#1836)",
    project: null,
  });
  assert.equal(shortTitle("A question", "loft").project, "loft", "no repo in the title: the project stays");
  assert.deepEqual(shortTitle("Fix #12 now", null), { text: "Fix #12 now", full: "Fix #12 now", project: null });
});

test("Open pull request and the Pull request link are one button", () => {
  const url = "https://github.com/o/r/pull/7";
  const v = itemView(item({ type: "pr_ready", links: [{ label: "Pull request", url }], actions: [{ kind: "open", label: "Open pull request", target: { url } }] }), HOST);
  assert.deepEqual(v.open.map((o) => o.label), ["Open pull request"]);
});
