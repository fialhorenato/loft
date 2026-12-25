// Run with `pnpm test` (Node's own test runner; Node strips the types).
import { test } from "node:test";
import assert from "node:assert/strict";
import { groupChoiceText, startDeliveryLabel, startDeliveryTitle, startGroups, startStep } from "../src/lib/startDelivery.ts";

test("idle, the button offers to start; pending, it says it's starting", () => {
  assert.equal(startDeliveryLabel(false), "Start delivery");
  assert.equal(startDeliveryLabel(true), "Starting delivery…");
});

test("the hover text says what Start delivery starts: a spec, a ticket on GitHub, or a ticket kept in Loft", () => {
  assert.equal(startDeliveryTitle({ spec: 40 }), "Starts spec #40's first ready ticket on the team's Dev.");
  assert.equal(startDeliveryTitle({ spec: 41, standalone: true }), "Opens #41's branch and draft PR and starts it on the team's Dev.");
  assert.equal(startDeliveryTitle({ spec: 1, standalone: true, local: true }, "PR card"), "Starts “PR card” on the team's Dev.", "no spec, and no number on GitHub");
  assert.equal(startDeliveryTitle({ spec: 1, local: true }), "Starts spec #1's first ready ticket on the team's Dev.", "a plan kept in Loft stays a spec");
});

test("Start asks which group delivers it only when agents of more than one group work in the project", () => {
  assert.deepEqual(startGroups({ groups: ["far", "near"] }), ["far", "near"]);
  for (const d of [{ groups: ["near"] }, { groups: [] }, {}, null, undefined]) assert.equal(startGroups(d), null);
  // Two groups: the choice comes first, then the warning about tickets waiting on another spec, then the start.
  assert.equal(startStep({ groups: ["far", "near"] }, null), "group");
  assert.equal(startStep({ groups: ["far", "near"] }, "far"), "start");
  assert.equal(startStep({ groups: ["far", "near"], waits_on: [{}] }, "far"), "warn");
  // One group: no question.
  assert.equal(startStep({ groups: ["near"] }, null), "start");
  assert.equal(startStep({ waits_on: [{}] }, null), "warn");
  assert.equal(groupChoiceText("loft", ["far", "near"], "spec"), "Agents of 2 groups work in loft. Which one delivers this spec? Its Lead and Devs build the tickets and its reviewers check them.");
  assert.equal(groupChoiceText("loft", ["a", "b", "c"], "ticket"), "Agents of 3 groups work in loft. Which one delivers this ticket? Its Lead and Devs build it and its reviewers check it.");
  // Start … first in the waits-on warning names the other spec: "this spec" would be the one on screen.
  assert.equal(groupChoiceText("passora", ["core", "mobile"], "spec", "get-loft/passora#156"), "Agents of 2 groups work in passora. Which one delivers get-loft/passora#156? Its Lead and Devs build its tickets and its reviewers check them.");
});
