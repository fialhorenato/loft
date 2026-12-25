// The Live view board's maths (#1120): its frames, where they sit, Fit, zoom, pan limits and the kept view.
import { test } from "node:test";
import assert from "node:assert/strict";
import { bestLayout, boardTeams, FRAME, clampPan, intoView, teamView, clampZoom, fitScale, fitView, frameHeight, loadView, minZoom, NO_TEAM, placeFrames, saveView, zoomAt } from "../src/lib/liveBoard.ts";
import type { LiveAgent } from "../src/lib/liveView.ts";

const agent = (id: string, over: Partial<LiveAgent> = {}): LiveAgent => ({
  id, name: id, project: "loft", group: "loft", role: "dev", avatar: { svg: "<svg/>" }, status: "idle", status_text: "", last_run_at: "2026-12-07T10:00:00Z", ...over,
});

test("frames: biggest team first, then A–Z, and the agents with no team in a last No team frame with no hub", () => {
  const teams = boardTeams([
    agent("z1", { group: "zeta" }), agent("z2", { group: "zeta", role: "lead" }),
    agent("a1", { group: "alpha" }), agent("b1", { group: "Beta" }),
    agent("solo", { group: "" }), agent("lonelead", { group: "", role: "lead" }),
  ]);
  assert.deepEqual(teams.map((t) => t.team), ["zeta", "alpha", "Beta", NO_TEAM]);
  assert.equal("lead" in teams[0].hub && teams[0].hub.lead.agent.id, "z2");
  assert.deepEqual(teams[3].hub, { name: NO_TEAM });
  assert.deepEqual(teams[3].cards.map((c) => c.agent.id), ["lonelead", "solo"], "a teamless Lead is a card there");
  assert.equal(boardTeams([agent("a")]).some((t) => t.team === NO_TEAM), false, "no No team frame when every agent has a team");
});

test("a frame's height: caption, border, padding and the taller of the Lead and the cards; on a phone the Lead's row on top", () => {
  const [withLead] = boardTeams([agent("l", { role: "lead" }), agent("a"), agent("b")]);
  assert.equal(frameHeight(withLead), 28 + 2 + 40 + 128);
  assert.equal(frameHeight(withLead, true), 28 + 2 + 32 + 56 + 12 + 128);
  const [leadOnly] = boardTeams([agent("l", { role: "lead" })]);
  assert.equal(frameHeight(leadOnly), 28 + 2 + 40 + 72, "the hub alone");
  assert.equal(frameHeight(leadOnly, true), 28 + 2 + 32 + 56);
});

test("placement: each frame in the shortest column, the leftmost on a tie", () => {
  const l = placeFrames([300, 100, 100, 50], 2, 600, 56);
  assert.deepEqual(l.at, [{ x: 0, y: 0 }, { x: 656, y: 0 }, { x: 656, y: 156 }, { x: 656, y: 312 }]);
  assert.deepEqual(l.size, { w: 1256, h: 362 });
  assert.deepEqual(placeFrames([100], 3, 600, 56).size, { w: 600, h: 100 }, "unused columns take no room");
});

test("the column count is the one that gives the largest Fit", () => {
  const heights = [400, 400, 400, 400];
  assert.equal(bestLayout(heights, { w: 2600, h: 800 }, 600, 56).size.w, 4 * 600 + 3 * 56, "a wide canvas: one row");
  assert.equal(bestLayout(heights, { w: 700, h: 2000 }, 600, 56).size.w, 600, "a tall one: one column");
});

test("Fit shows the whole board centred, never above 100%", () => {
  assert.equal(fitScale({ w: 500, h: 300 }, { w: 1440, h: 900 }), 1);
  assert.equal(fitScale({ w: 2000, h: 500 }, { w: 1048, h: 900 }), 0.5);
  assert.deepEqual(fitView({ w: 2000, h: 500 }, { w: 1048, h: 900 }), { x: 24, y: 325, z: 0.5, fit: true });
});

test("zoom: from Fit (or 25% when Fit is larger) to 200%, around the pointer", () => {
  assert.equal(minZoom(0.1), 0.1);
  assert.equal(minZoom(0.8), 0.25);
  assert.equal(clampZoom(5, 0.5), 2);
  assert.equal(clampZoom(0.05, 0.1), 0.1);
  const v = zoomAt({ x: 0, y: 0, z: 1, fit: true }, 2, 100, 50, 0.5);
  assert.deepEqual(v, { x: -100, y: -50, z: 2, fit: false }, "the point under the pointer stays put");
});

test("pan: at least 96px of the board stays on the canvas", () => {
  const board = { w: 1000, h: 1000 };
  const canvas = { w: 800, h: 600 };
  assert.deepEqual(clampPan({ x: 5000, y: -5000, z: 1, fit: false }, board, canvas), { x: 704, y: -904, z: 1, fit: false });
  const v = { x: 10, y: 10, z: 1, fit: false };
  assert.equal(clampPan(v, board, canvas), v, "unchanged when in range");
});

test("the view is kept for the tab's session; a bad or blocked one is no error", () => {
  const m = new Map<string, string>();
  const store = { getItem: (k: string) => m.get(k) ?? null, setItem: (k: string, v: string) => void m.set(k, v) };
  assert.equal(loadView(store), null);
  saveView({ x: 1, y: 2, z: 0.5, fit: false }, store);
  assert.deepEqual(loadView(store), { x: 1, y: 2, z: 0.5, fit: false });
  m.set("loft:live-board-view", '{"x":1,"y":2,"z":0}');
  assert.equal(loadView(store), null);
  const blocked = { getItem: () => { throw new Error("blocked"); }, setItem: () => { throw new Error("blocked"); } };
  assert.equal(loadView(blocked), null);
  saveView({ x: 0, y: 0, z: 1, fit: true }, blocked);
});

test("zoom to a team: all of it centred at 70% or more (100% at most); a taller team fits its width from its top", () => {
  const canvas = { w: 1440, h: 800 };
  assert.deepEqual(teamView({ x: 100, y: 200, w: 600, h: 300 }, canvas), { x: 420 - 100, y: 250 - 200, z: 1, fit: false }, "a small team at 100%");
  const mid = teamView({ x: 0, y: 0, w: 600, h: 900 }, canvas);
  assert.ok(Math.abs(mid.z - 752 / 900) < 1e-9, "a team that fits at 84% shows whole");
  assert.equal(mid.y, (800 - 900 * mid.z) / 2);
  assert.deepEqual(teamView({ x: 656, y: 100, w: 600, h: 1400 }, canvas), { x: 420 - 656, y: 24 - 100, z: 1, fit: false }, "a tall team: its width at 100%, from its top");
  const phone = teamView({ x: 0, y: 0, w: 372, h: 1000 }, { w: 390, h: 600 }, FRAME.phone.zoomPad);
  assert.equal(Math.round(phone.z * 100), 98, "on a phone, about 100%, 12px each side");
  assert.equal(phone.y, 12);
});

test("into view: the least move that puts a rect 16px inside the canvas, or the same view", () => {
  const v = { x: 0, y: 0, z: 0.5, fit: true };
  const canvas = { w: 1000, h: 800 };
  assert.equal(intoView(v, { x: 100, y: 100, w: 200, h: 60 }, canvas), v);
  assert.deepEqual(intoView(v, { x: 100, y: 1600, w: 200, h: 60 }, canvas), { x: 0, y: 800 - 16 - 830, z: 0.5, fit: false });
  assert.deepEqual(intoView(v, { x: -100, y: 100, w: 200, h: 60 }, canvas), { x: 66, y: 0, z: 0.5, fit: false });
});
