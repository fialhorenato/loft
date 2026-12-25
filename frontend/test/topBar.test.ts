// The top bar in jsdom (#1025): Needs you's one count, the status pill and its "This Mac" menu, and the readings in the
// bar or in the menu by the setting, applied as Settings saves it. jsdom has no layout: the width rules are classes.
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { JSDOM } from "jsdom";
import { createServer, type ViteDevServer } from "vite";
import { act, createElement as h, type ReactNode } from "react";

const dom = new JSDOM("<!doctype html><body></body>", { url: "http://localhost/", pretendToBeVisual: true });
Object.assign(globalThis, { window: dom.window, document: dom.window.document, IS_REACT_ACT_ENVIRONMENT: true });
for (const k of ["HTMLElement", "Node", "Event", "MouseEvent", "KeyboardEvent", "CustomEvent", "localStorage", "getComputedStyle", "requestAnimationFrame", "cancelAnimationFrame"]) Object.assign(globalThis, { [k]: (dom.window as any)[k] });
const matchMedia = (query: string) => ({ matches: false, media: query, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {} });
Object.assign(dom.window, { matchMedia });
// The event stream: opens at once, and a test sends events through `send`.
let stream: { onopen: (() => void) | null; onmessage: ((m: { data: string }) => void) | null } | null = null;
Object.assign(globalThis, {
  matchMedia,
  EventSource: class {
    onopen: (() => void) | null = null;
    onmessage: ((m: { data: string }) => void) | null = null;
    onerror: (() => void) | null = null;
    constructor() {
      stream = this;
      setTimeout(() => this.onopen?.(), 0);
    }
    addEventListener() {}
    removeEventListener() {}
    close() {}
  },
  ResizeObserver: class { observe() {} unobserve() {} disconnect() {} },
});

const item = (id: string, type: string, seen: boolean) => ({ id, type, urgency: 3, agent: null, task_id: null, title: id, reason: "", text: "", created_at: "2026-12-08T10:00:00Z", age_seconds: 0, links: [], actions: [], project: null, seen });
let needsYou = [item("question:q1", "question", false), item("permission:p1", "permission", true), item("question:q2", "question", true)];
// While set, each Needs you list waits here, holding the items as they were when it was asked, until the test answers it.
let held: ((r: Response) => void)[] | null = null;
const waiting = { phase: "waiting", current: "9d45796", latest: "abc1234", running_agents: 6, error: null, why: null, branch: "main" };
let update: object = waiting;
const usageAt = (session: number) => ({ windows: [{ key: "five_hour", label: "session", percent: session, resets_at: null }, { key: "seven_day", label: "week", percent: 48.4, resets_at: null }], error: null });
let usage: object = usageAt(48);
// Update to's clicks (the sha each one sends), and the server's refusal to answer them with, if any.
const installs: string[] = [];
let refuse: string | null = null;
globalThis.fetch = (async (url: string, init?: RequestInit) => {
  const json = (v: unknown) => new Response(JSON.stringify(v));
  if (url.includes("/api/settings")) return json({ settings: { readings_in_bar: false, show_simulator: false } });
  if (url.includes("/api/info")) return json({ platform: "macos", features: ["simulator"] });
  if (url.includes("/api/needs-you")) {
    const list = { version: 1, count: needsYou.length, urgent: 0, new: 0, new_urgent: 0, generated_at: "", items: needsYou };
    if (held) return new Promise((r) => held!.push(() => r(json(list))));
    return json(list);
  }
  if (url.includes("/api/update/install")) {
    installs.push(JSON.parse(String(init?.body)).sha);
    return refuse ? new Response(JSON.stringify({ error: refuse }), { status: 409 }) : json({ ok: true });
  }
  if (url.includes("/api/update")) return json(update);
  if (url.includes("/api/usage")) return json(usage);
  if (url.includes("/api/system")) return json({ cpu_temp_c: 78.2, level: "nominal", mem_used_bytes: 73 * 2 ** 30, mem_total_bytes: 100 * 2 ** 30, mem_level: "high", sampled_at: null });
  if (url.includes("/api/agents")) return json([]);
  return new Promise(() => {});
}) as typeof fetch;

let vite: ViteDevServer;
let MemoryRouter: (p: object) => ReactNode;
let createRoot: typeof import("react-dom/client").createRoot;
before(async () => {
  ({ createRoot } = await import("react-dom/client"));
  vite = await createServer({ logLevel: "silent", appType: "custom", server: { middlewareMode: true, hmr: false } });
  ({ MemoryRouter } = await vite.ssrLoadModule("/test/withRouter.ts"));
});
after(() => vite.close());

const flush = () => act(async () => void (await new Promise((r) => setTimeout(r, 0))));
const send = (ev: object) => act(async () => stream!.onmessage!({ data: JSON.stringify(ev) }));
async function render(at = "/") {
  const { TopBar } = await vite.ssrLoadModule("/src/components/TopBar.tsx");
  const { useLiveConnection } = await vite.ssrLoadModule("/src/lib/events.ts");
  function Bar() {
    return h(TopBar, { live: useLiveConnection() });
  }
  const div = document.body.appendChild(document.createElement("div"));
  const root = createRoot(div);
  await act(async () => root.render(h(MemoryRouter as any, { initialEntries: [at] }, h(Bar))));
  for (let i = 0; i < 4; i++) await flush();
  return { div, done: () => act(() => root.unmount()) };
}
const needsYouButton = (div: Element) => div.querySelector<HTMLAnchorElement>('a[href="/needs-you"]')!;
const pill = (div: Element) => div.querySelector<HTMLButtonElement>('button[aria-label^="This Mac"]')!;
/** The pill's text as it reads from 1280 px, without the word that stands in for the label below it. */
const wide = (p: Element) => [...p.childNodes].filter((n) => !(n as Element).matches?.("[data-pill-word]")).map((n) => n.textContent).join("");
const menu = (div: Element) => div.querySelector('[role=dialog][aria-label="This Mac"]');
const bar = (div: Element) => div.querySelector('[role=group][aria-label="Usage and this Mac"]');

test("Needs you shows one count, in the warn tone: what's unseen plus every pending permission, seen or not", async () => {
  needsYou = [item("question:q1", "question", false), item("permission:p1", "permission", true), item("question:q2", "question", true)];
  const { div, done } = await render();
  try {
    const b = needsYouButton(div);
    assert.equal(b.textContent, "Needs you2");
    assert.equal(b.getAttribute("aria-label"), "Needs you: 2 things need you");
    assert.ok(b.querySelector(".bg-warn"), "the count is in the warn tone");
    assert.ok(b.classList.contains("btn"));
    // No shield of its own any more: the permission is in this one count.
    assert.equal(div.querySelector('[aria-label$="pending"]'), null);

    // The permission is answered: its event counts at once, without waiting for the list's own.
    needsYou = [item("question:q1", "question", false)];
    await send({ type: "permission", request: { id: "p1", status: "allowed_once" } });
    await flush();
    assert.equal(needsYouButton(div).textContent, "Needs you1");

    // Everything seen: a quiet ghost button with no count.
    needsYou = [item("question:q1", "question", true)];
    await send({ type: "needs_you", count: 1, urgent: 0, new: 0, new_urgent: 0, ids: ["question:q1"] });
    await flush();
    const quiet = needsYouButton(div);
    assert.equal(quiet.textContent, "Needs you");
    assert.equal(quiet.getAttribute("aria-label"), "Needs you: Nothing needs you");
    assert.ok(quiet.classList.contains("btn-ghost") && !quiet.classList.contains("btn"), "ghost");
  } finally {
    done();
  }
});

test("two Needs you events close together: the count is the latest list's, even when the older one answers last", async () => {
  needsYou = [item("question:q1", "question", false)];
  const { div, done } = await render();
  try {
    assert.equal(needsYouButton(div).textContent, "Needs you1");
    held = [];
    needsYou = [item("question:q1", "question", false), item("question:q2", "question", false)];
    await send({ type: "needs_you", count: 2, urgent: 0, new: 2, new_urgent: 0, ids: [] });
    needsYou = [item("question:q1", "question", false), item("question:q2", "question", false), item("question:q3", "question", false)];
    await send({ type: "needs_you", count: 3, urgent: 0, new: 3, new_urgent: 0, ids: [] });
    const [older, newer] = held;
    held = null;
    await act(async () => newer(new Response()));
    await flush();
    await act(async () => older(new Response()));
    await flush();
    assert.equal(needsYouButton(div).textContent, "Needs you3", "the older list doesn't undo the newer count");
  } finally {
    held = null;
    done();
  }
});

test("the pill says live and the update's notice; its menu has the time, Loft, Update, the readings and the Settings link", async () => {
  const { div, done } = await render();
  try {
    const p = pill(div);
    assert.equal(wide(p), "live·update waiting");
    assert.equal(p.getAttribute("aria-label"), "This Mac: live, session 48% used, update waiting");
    // Below 1280 the notice gives way to its dot and a word (the readings are in the menu).
    assert.deepEqual([...p.querySelectorAll(".max-xl\\:hidden")].map((s) => s.textContent), ["update waiting"]);
    assert.deepEqual([...p.querySelectorAll(".xl\\:hidden")].map((s) => s.textContent), ["waiting"]);
    assert.equal(menu(div), null);

    await act(async () => p.click());
    const m = menu(div)!;
    assert.equal(p.getAttribute("aria-expanded"), "true");
    assert.match(m.textContent!, /^This Mac \d{1,2}:\d{2}/, "the time");
    assert.match(m.textContent!, /LoftLiveruns 9d45796/);
    assert.match(m.querySelector("[data-update]")!.textContent!, /^UpdateWaiting for 6 agentsmain$/);
    const rows = [...m.querySelectorAll("[data-reading]")];
    assert.deepEqual(rows.map((r) => r.textContent), ["Session48%", "Week48%", "RAM73%", "Temp78°"]);
    assert.ok(rows.every((r) => !r.classList.contains("xl:hidden")), "Menu: the readings stay in the menu at every width");
    assert.ok(rows[2].querySelector(".bg-warn"), "high memory in the warn tone");
    assert.equal(m.querySelector("a")!.getAttribute("href"), "/settings/updates");
    assert.equal(bar(div), null, "Menu: no meters in the bar");

    // Esc closes it, and from inside the menu hands focus back to the pill.
    m.querySelector<HTMLAnchorElement>("a")!.focus();
    await act(async () => document.dispatchEvent(new dom.window.KeyboardEvent("keydown", { key: "Escape" })));
    assert.equal(menu(div), null);
    assert.ok(document.activeElement === pill(div), "focus back on the pill");
  } finally {
    done();
  }
});

test("Bar puts the readings in the bar from 1280 px, and the menu then keeps only Loft and Update; the saved setting applies at once", async () => {
  const { SETTINGS_SAVED } = await vite.ssrLoadModule("/src/pages/Settings.tsx");
  const { div, done } = await render();
  try {
    assert.equal(bar(div), null);
    await act(async () => window.dispatchEvent(new CustomEvent(SETTINGS_SAVED, { detail: { readings_in_bar: true } })));
    const meters = bar(div)!;
    assert.ok(meters, "Saved as Bar: the meters show without a reload");
    assert.equal(meters.textContent, "Session48%Week48%RAM73%Temp78°");
    assert.ok(meters.classList.contains("max-xl:hidden"), "below 1280 they always go in the menu");
    // With the five tabs the bars wait for 1440 (at 1280 full readings push the gear into the gutter); beside a sixth
    // tab for 1536.
    const barsHide = (cls: string) => [...meters.querySelectorAll(".w-\\[34px\\]")].map((b) => b.classList.contains(cls));
    assert.deepEqual(barsHide("max-[90rem]:hidden"), [true, true, true], "five tabs: bars from 1440");
    assert.deepEqual(barsHide("max-2xl:hidden"), [false, false, false]);
    await act(async () => window.dispatchEvent(new CustomEvent(SETTINGS_SAVED, { detail: { readings_in_bar: true, show_simulator: true } })));
    assert.deepEqual(barsHide("max-2xl:hidden"), [true, true, true], "a sixth tab: bars from 1536");
    // With the meters in the bar the notice gives way below 1440 already.
    assert.equal(pill(div).querySelectorAll(".max-\\[90rem\\]\\:hidden").length, 1);
    assert.equal(pill(div).querySelector(".min-\\[90rem\\]\\:hidden")!.textContent, "waiting", "and its word shows below 1440");

    await act(async () => pill(div).click());
    const rows = [...menu(div)!.querySelectorAll("[data-reading]")];
    assert.equal(rows.length, 4);
    assert.ok(rows.every((r) => r.classList.contains("xl:hidden")), "in the menu only below 1280");
    assert.ok(menu(div)!.querySelector("[data-update]"), "Loft and Update stay");

    await act(async () => window.dispatchEvent(new CustomEvent(SETTINGS_SAVED, { detail: { readings_in_bar: false } })));
    assert.equal(bar(div), null, "back to Menu");
  } finally {
    done();
  }
});

test("the pill has the session's ring in its tone, with its tooltip, wherever the meters aren't; none without usage (#1110)", async () => {
  const { SETTINGS_SAVED } = await vite.ssrLoadModule("/src/pages/Settings.tsx");
  const ring = (div: Element) => pill(div).querySelector<HTMLElement>("[data-ring]");
  const circle = (div: Element) => ring(div)!.querySelectorAll("circle")[1];
  try {
    let { div, done } = await render();
    try {
      assert.equal(ring(div)!.dataset.ring, "normal");
      assert.equal(ring(div)!.getAttribute("title"), "Session: 48% used. Reset time unknown");
      assert.equal(ring(div)!.getAttribute("aria-hidden"), "true", "the pill's label says it");
      assert.ok(!ring(div)!.classList.contains("xl:hidden"), "in the menu: at every width");
      assert.equal(circle(div).getAttribute("stroke-dasharray"), "48 100");
      assert.ok(circle(div).classList.contains("stroke-accent"));
      assert.equal(wide(pill(div)), "live·update waiting", "it adds no text");
      await act(async () => window.dispatchEvent(new CustomEvent(SETTINGS_SAVED, { detail: { readings_in_bar: true } })));
      assert.ok(ring(div)!.classList.contains("xl:hidden"), "in the bar: only below 1280, where the meters hide");
      assert.equal(pill(div).getAttribute("aria-label"), "This Mac: live, session 48% used, update waiting");
      await act(async () => window.dispatchEvent(new CustomEvent(SETTINGS_SAVED, { detail: { readings_in_bar: false } })));
    } finally {
      done();
    }
    for (const [pct, tone, cls] of [[80, "warn", "stroke-warn"], [95, "bad", "stroke-bad"]] as const) {
      usage = usageAt(pct);
      ({ div, done } = await render());
      try {
        assert.equal(ring(div)!.dataset.ring, tone);
        assert.ok(circle(div).classList.contains(cls));
        assert.equal(circle(div).getAttribute("stroke-dasharray"), `${pct} 100`);
      } finally {
        done();
      }
    }
    usage = { windows: [], error: "not signed in" };
    ({ div, done } = await render());
    try {
      assert.equal(ring(div), null, "usage unavailable: no ring");
    } finally {
      done();
    }
  } finally {
    usage = usageAt(48);
  }
});

test("a failed or blocked update says why in the menu's foot, in place of the usual line, and keeps the Settings link; a restart's note hides that line (#1109)", async () => {
  try {
    for (const [over, why] of [[{ phase: "error", error: "cargo build failed" }, "cargo build failed"], [{ phase: "blocked", why: "Loft's checkout has local changes." }, "Loft's checkout has local changes."]] as const) {
      update = { ...waiting, ...over };
      const { div, done } = await render();
      try {
        await act(async () => pill(div).click());
        const m = menu(div)!;
        const reason = m.querySelector("[data-update-reason]")!;
        assert.equal(reason.textContent, why);
        for (const c of ["text-fg-2", "whitespace-normal", "line-clamp-2"]) assert.ok(reason.classList.contains(c), `${why}: ${c}`);
        assert.doesNotMatch(m.textContent!, /Updates install when the agents are idle/);
        assert.equal(m.querySelector('a[href="/settings/updates"]')!.textContent, "Settings");
      } finally {
        done();
      }
    }
    // A restart's note under the Update row says why it hasn't happened: the usual line would contradict it.
    update = { ...waiting, phase: "restart", latest: null, running_agents: 0, why: "restart failed: exec: permission denied" };
    let { div, done } = await render();
    try {
      await act(async () => pill(div).click());
      assert.equal(menu(div)!.querySelector("[data-restart-note]")!.textContent, "Restart failed: exec: permission denied", "as a sentence");
      assert.match(menu(div)!.textContent!, /denied.*Settings$/);
      assert.doesNotMatch(menu(div)!.textContent!, /Updates install when the agents are idle/);
    } finally {
      done();
    }
    // With agents running and new runs held, the note has a clause more: three lines, so a phone's narrow column keeps it (#1131).
    update = { ...waiting, phase: "restart", latest: null, running_agents: 1, held_runs: 1, why: "1 agent is running; restarts when they finish" };
    ({ div, done } = await render());
    try {
      await act(async () => pill(div).click());
      const note = menu(div)!.querySelector("[data-restart-note]")!;
      assert.equal(note.textContent, "1 agent is running; restarts when they finish; 1 new run waits for it");
      assert.ok(note.classList.contains("line-clamp-3"));
    } finally {
      done();
    }
    update = waiting;
    ({ div, done } = await render());
    try {
      await act(async () => pill(div).click());
      assert.match(menu(div)!.textContent!, /Updates install when the agents are idle\.Settings$/);
      assert.equal(menu(div)!.querySelector("[data-update-reason]"), null);
    } finally {
      done();
    }
  } finally {
    update = waiting;
  }
});

test("while an update builds, the pill names its step and the menu's Update row its time; a failed step names itself (#1043)", async () => {
  const since = new Date(Date.now() - 65_000).toISOString();
  update = { ...waiting, phase: "updating", latest: "def5678", branch: "develop", step: "Pulling develop", step_since: since };
  try {
    let { div, done } = await render();
    try {
      const p = pill(div);
      assert.equal(wide(p), "live·Pulling develop");
      assert.equal(p.querySelector("[data-pill-word]")!.textContent, "updating");
      assert.equal(div.querySelector('button[aria-label^="Help"]')!.getAttribute("aria-label"), "Help: Pulling develop", "the phone's Help says the same step");
      assert.equal(p.getAttribute("aria-label"), "This Mac: live, session 48% used, Pulling develop");
      assert.equal(p.getAttribute("title"), "Pulling develop. Building def5678 from develop; loft restarts when done.");
      await act(async () => p.click());
      assert.match(menu(div)!.querySelector("[data-update]")!.textContent!, /^Update✻1m 5sPulling developdevelop$/);
    } finally {
      done();
    }
    update = { ...waiting, phase: "error", error: "Building web failed: `pnpm run build` failed: error TS2304" };
    ({ div, done } = await render());
    try {
      assert.equal(wide(pill(div)), "live·failed building web");
      // A long step truncates in place of pushing the bar off screen: the pill, its box and the label may shrink.
      const label = pill(div).querySelector("[data-pill-label]")!;
      assert.ok(label.classList.contains("truncate") && label.classList.contains("min-w-0"));
      assert.ok(pill(div).classList.contains("min-w-0") && pill(div).classList.contains("max-w-full"));
      assert.ok(pill(div).parentElement!.classList.contains("min-w-0"));
    } finally {
      done();
    }
  } finally {
    update = waiting;
  }
});

test("an update that waits for the click: the pill says so (its dot below 1280), and the menu's Update row offers Update to <sha> with the commit's subject", async () => {
  const sha = "abc1234def5678abc1234def5678abc1234def56";
  update = { ...waiting, phase: "available", branch: "develop", latest_sha: sha, subject: "Fix the Needs you count" };
  const { Toaster } = await vite.ssrLoadModule("/src/components/FloatingBar.tsx");
  const toasts = document.body.appendChild(document.createElement("div"));
  const toaster = createRoot(toasts);
  await act(async () => toaster.render(h(Toaster)));
  const { div, done } = await render();
  try {
    const p = pill(div);
    assert.equal(wide(p), "live·update available");
    assert.equal(p.getAttribute("aria-label"), "This Mac: live, session 48% used, update available");
    assert.deepEqual([...p.querySelectorAll(".max-xl\\:hidden")].map((s) => s.textContent), ["update available"]);
    assert.equal(p.querySelector(".xl\\:hidden[data-pill-word]")!.textContent, "update", "below 1280 a word stays beside the dot");
    assert.ok(!p.querySelector(".bg-accent")!.classList.contains("max-xl:hidden"), "its dot stays at every width");

    await act(async () => p.click());
    const row = menu(div)!.querySelector("[data-update]")!;
    assert.equal(row.querySelector("[data-update-label]")!.textContent, "Available");
    const subject = row.querySelector("[data-subject]")!;
    assert.equal(subject.textContent, "Fix the Needs you count");
    assert.ok(subject.classList.contains("line-clamp-2") && !subject.classList.contains("truncate"), "two lines: a phone has no hover title");
    // The top bar is whitespace-nowrap: without its own whitespace-normal the subject stays on one line.
    for (const c of ["whitespace-normal", "min-w-0"]) assert.ok(subject.classList.contains(c), `subject: ${c}`);
    assert.equal(row.querySelector("[data-branch]")!.textContent, "develop");
    // It installs on the click only, not when the agents are idle.
    assert.match(menu(div)!.textContent!, /This update waits for your click\.Settings$/);
    assert.doesNotMatch(menu(div)!.textContent!, /Updates install when the agents are idle/);
    const button = [...row.querySelectorAll("button")].find((b) => b.textContent === "Update to abc1234")!;
    assert.ok(button, "Update to <sha>");
    assert.equal(button.title, `${sha}\nFix the Needs you count`);

    // Refused (the branch moved on): the server's sentence in a toast, and the button is free again.
    refuse = "The branch moved on: Loft now offers 0123456.";
    await act(async () => button.click());
    await flush();
    assert.deepEqual(installs, [sha], "the full sha, never the 7-character one");
    assert.match(toasts.textContent!, /The branch moved on: Loft now offers 0123456\./);
    assert.equal(button.textContent, "Update to abc1234");

    // Accepted: busy until the status moves on.
    refuse = null;
    await act(async () => button.click());
    await flush();
    assert.deepEqual(installs, [sha, sha]);
    assert.equal(button.textContent, "Updating…");
  } finally {
    done();
    act(() => toaster.unmount());
    update = waiting;
    installs.length = 0;
    refuse = null;
  }
});

test("below 768 px, where the pill hides, Help carries the update's dot and its menu the Update row", async () => {
  update = { ...waiting, phase: "available", branch: "develop", latest_sha: "abc1234def5678abc1234def5678abc1234def56", subject: "Fix it" };
  const { div, done } = await render();
  try {
    const help = div.querySelector<HTMLButtonElement>('button[aria-label^="Help"]')!;
    assert.equal(help.getAttribute("aria-label"), "Help: update available");
    const dot = help.querySelector("[data-help-notice]")!;
    assert.ok(dot.classList.contains("md:hidden") && dot.classList.contains("bg-accent"), "the notice's dot, on a phone only");
    await act(async () => help.click());
    const row = div.querySelector('[role=menu][aria-label="Help"] [data-update]')!;
    assert.ok(row.parentElement!.classList.contains("md:hidden"), "from 768 px the pill's menu has it");
    assert.ok([...row.querySelectorAll("button")].some((b) => b.textContent === "Update to abc1234"));
  } finally {
    done();
    update = waiting;
  }
  // A build waiting for its restart: Help's menu offers Restart, with the same 44 px hit area as Update to.
  update = { ...waiting, phase: "restart" };
  const r = await render();
  try {
    await act(async () => r.div.querySelector<HTMLButtonElement>('button[aria-label^="Help"]')!.click());
    const restart = [...r.div.querySelectorAll('[role=menu][aria-label="Help"] [data-update] button')].find((b) => b.textContent === "Restart")!;
    assert.ok(restart, "Restart in Help's menu");
    assert.ok(restart.classList.contains("hit-44"), "Restart: 44 px hit area");
  } finally {
    r.done();
    update = waiting;
  }
  // Up to date: no dot on Help.
  update = { ...waiting, phase: "up_to_date" };
  const up = await render();
  try {
    assert.equal(up.div.querySelector('button[aria-label="Help"] [data-help-notice]'), null);
  } finally {
    up.done();
    update = waiting;
  }
});

test("Home is a tab, lit on the Home's Overview and Stats, and hidden below 768 px where the logo is Home", async () => {
  const { div, done } = await render();
  try {
    const home = div.querySelector('header nav a[aria-label="Home"]')!;
    assert.equal(home.getAttribute("aria-current"), "page");
    assert.ok(home.parentElement!.classList.contains("max-md:hidden"));
    assert.equal(div.querySelector('a[aria-label="Loft home"]')!.getAttribute("href"), "/");
    assert.ok(pill(div).parentElement!.classList.contains("max-md:hidden"), "the pill hides below 768 too");
    // On a phone Needs you (30 px), Help and Settings (28 px) are 44 px apart centre to centre (hit-44).
    assert.ok(needsYouButton(div).closest(".ml-auto")!.classList.contains("max-md:gap-4"));
  } finally {
    done();
  }
  for (const [at, lit] of [["/stats", "page"], ["/projects", null]] as const) {
    const { div, done } = await render(at);
    try {
      assert.equal(div.querySelector('header nav a[aria-label="Home"]')!.getAttribute("aria-current"), lit, at);
    } finally {
      done();
    }
  }
});

test("the Agents tab's unread dot reaches past its icon by less than the gap before the label, so it never covers the label", async () => {
  const { div, done } = await render();
  const ids = Array.from({ length: 12 }, (_, i) => `a${i}`);
  for (const id of ids) await send({ type: "agent_updated", agent: { id, unread_reply: true } });
  try {
    const dot = div.querySelector<HTMLElement>('nav a[aria-label="Agents"] span[title="12 Unread replies"]')!;
    assert.equal(dot.textContent, "9+");
    // Tailwind's spacing unit is 4 px: the dot's `-right-N` is how far it reaches past the icon, the tab's `gap-N` the space before the label.
    const units = (el: Element, re: RegExp) => Number([...el.classList].map((c) => re.exec(c)?.[1]).find(Boolean));
    const reach = units(dot, /^-right-([\d.]+)$/);
    const gap = units(dot.closest("a")!, /^gap-([\d.]+)$/);
    assert.ok(reach < gap, `the dot reaches ${reach * 4} px past the icon, the label starts ${gap * 4} px after it`);
  } finally {
    for (const id of ids) await send({ type: "agent_deleted", agent_id: id });
    done();
  }
});
