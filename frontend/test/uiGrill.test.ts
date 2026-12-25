// Run with `npm test` (Node's own test runner; Node strips the types).
import { test } from "node:test";
import assert from "node:assert/strict";
import { endCardHeading, sendRoute, UI_GRILL_HINT, uiGrillCommand, uiGrillHold, uiGrillRouteView, uiGrillStartedLabel, uiGrillState } from "../src/lib/uiGrill.ts";
import { splitCommand } from "../src/lib/commandHighlight.ts";

const grill = { agent_id: "d1", agent_name: "Iris", message: "Grill me on the UI of spec #40: Offline mode" };

test("a spec with a UI grill offers the button until it starts", () => {
  assert.equal(uiGrillState(grill, false), "offer");
  assert.equal(uiGrillState(grill, true), "started", "started from this card");
  assert.equal(uiGrillState({ ...grill, sent_at: "2026-12-01T10:00:00Z" }, false), "started", "started elsewhere, or before a reload");
});

test("a spec without UI tickets or without a Designer has no UI grill", () => {
  assert.equal(uiGrillState(undefined, false), null);
  assert.equal(uiGrillState(null, true), null);
});

test("once started, the card links to the Designer's chat", () => {
  assert.equal(uiGrillStartedLabel(grill), "UI grill started · open Iris's chat");
});

test("the card of a UI grill's end says so; a planning grill's stays as it was", () => {
  assert.equal(endCardHeading({ kind: "ui", repo: "octo/app" }, 1), "UI grill done · octo/app");
  assert.equal(endCardHeading({ kind: "ui", repo: "" }, 1), "UI grill done · kept in Loft");
  assert.equal(endCardHeading({ repo: "octo/app" }, 1), "Planning done · octo/app");
  assert.equal(endCardHeading({ repo: "octo/app" }, 2), "Planning done");
});

test("while the spec's UI grill runs, Start delivery waits and says why", () => {
  const hold = uiGrillHold({ started: false, ui_grill: { agent_id: "d1", agent_name: "Iris" } });
  assert.deepEqual(hold, { agent_id: "d1", label: "UI grill in progress · open Iris's chat", title: "Start delivery waits for Iris's UI grill: it starts once that grill ends or is stopped." });
});

test("with no UI grill running, or once started, nothing holds Start delivery", () => {
  assert.equal(uiGrillHold({ started: false }), null, "no UI grill, or an older server");
  assert.equal(uiGrillHold({ started: false, ui_grill: null }), null, "ended or stopped");
  assert.equal(uiGrillHold({ started: true, ui_grill: { agent_id: "d1", agent_name: "Iris" } }), null);
  assert.equal(uiGrillHold(null), null, "no Delivery");
});

test("/grill-ui takes the text after it as the topic, and waits for one without it", () => {
  const names = ["/grill", "/grill-ui", "/compact"];
  const cmd = splitCommand("/grill-ui o card de PR", names)!;
  assert.deepEqual(cmd, { command: "/grill-ui", rest: "o card de PR" });
  assert.deepEqual(uiGrillCommand(cmd.rest), { topic: "o card de PR" });
  assert.deepEqual(splitCommand("/grill the login flow", names), { command: "/grill", rest: "the login flow" }, "/grill stays a planning grill");
  assert.deepEqual(uiGrillCommand(splitCommand("/GRILL-UI   ", names)!.rest), { hint: UI_GRILL_HINT });
  assert.equal(UI_GRILL_HINT, "Add what to design, like the PR card, or #N for a spec or ticket not started yet, then press Enter.");
});

test("/grill and /grill-ui with images start their grill; any other command with images goes as a message", () => {
  const names = ["/grill", "/grill-ui", "/compact"];
  const route = (text: string, images: boolean) => sendRoute(splitCommand(text, names, null)?.command, images);
  assert.equal(route("/grill-ui the PR card, like these", true), "grill-ui");
  assert.equal(route("/grill pricing", true), "grill");
  assert.equal(route("/grill-ui", true), "grill-ui", "no topic: the hint shows, and the images stay attached");
  assert.equal(route("/compact keep the plan", true), "message", "/compact with images goes as a message with them");
  assert.equal(route("look at these", true), "message");
  // Without images, nothing changes.
  assert.equal(route("/grill-ui the PR card", false), "grill-ui");
  assert.equal(route("/grill pricing", false), "grill");
  assert.equal(route("/compact keep the plan", false), "command");
  assert.equal(route("hello", false), "message");
  assert.deepEqual(uiGrillCommand(splitCommand("/grill-ui", names)!.rest), { hint: UI_GRILL_HINT });
});

test("the end of a UI grill on a free topic shows its ticket's repo", () => {
  assert.equal(endCardHeading({ kind: "ui", repo: "octo/app" }, 1), "UI grill done · octo/app");
});

test("/grill-ui sent to the team's Designer links to its chat", () => {
  const started = { outcome: "started" as const, agent_id: "d1", agent_name: "Iris", topic: "the PR card" };
  assert.deepEqual(uiGrillRouteView(started, false), { warn: false, link: { to: "d1", label: "open Iris's chat" }, offer: false });
});

test("/grill-ui refused while the Designer is in another grill warns, with the same link", () => {
  const busy = { outcome: "busy" as const, agent_id: "d1", agent_name: "Iris", topic: "the PR card" };
  assert.deepEqual(uiGrillRouteView(busy, false), { warn: true, link: { to: "d1", label: "open Iris's chat" }, offer: false });
});

test("/grill-ui in a team with no Designer offers to ask lofty for one, until it is sent", () => {
  const setup = { agent_id: "loft", message: "Set up a Designer for the app group…" };
  const alone = { outcome: "no_designer" as const, topic: "the PR card", setup };
  assert.deepEqual(uiGrillRouteView(alone, false), { warn: true, link: null, offer: true });
  const sent = { warn: true, link: { to: "loft", label: "Sent to lofty · open its chat" }, offer: false };
  assert.deepEqual(uiGrillRouteView(alone, true), sent, "sent from this line");
  assert.deepEqual(uiGrillRouteView({ ...alone, setup: { ...setup, sent_at: "2026-12-02T10:00:00Z" } }, false), sent, "sent elsewhere, or before a reload");
});
