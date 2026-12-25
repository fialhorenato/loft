import { test } from "node:test";
import assert from "node:assert/strict";
import { approvalNote, canAlwaysAllow, remembersAllow } from "../src/lib/permission.ts";

test("a Kill offers Always allow only when Loft made a rule", () => {
  assert.equal(canAlwaysAllow({ tool_name: "Kill", rule: "Kill(/d/*/App)" }), true);
  assert.equal(canAlwaysAllow({ tool_name: "Kill", rule: "" }), false);
});

test("a change to the user's checkout never offers it", () => {
  assert.equal(canAlwaysAllow({ tool_name: "Checkout", rule: "" }), false);
  assert.equal(canAlwaysAllow({ tool_name: "Checkout", rule: "Checkout(/d/loft)" }), false);
});

test("a probe or watch command never offers it", () => {
  assert.equal(canAlwaysAllow({ tool_name: "Probe", rule: "" }), false);
  assert.equal(canAlwaysAllow({ tool_name: "Probe", rule: "Bash(gh *)" }), false);
});

test("other tools always offer it", () => {
  assert.equal(canAlwaysAllow({ tool_name: "Bash", rule: "Bash(git *)" }), true);
  assert.equal(canAlwaysAllow({ tool_name: "Bash", rule: "" }), true);
});

test("a probe or watch says when it waits for the user or wasn't approved", () => {
  assert.equal(approvalNote({ enabled: true, approved: false }), "waiting for you to allow its command");
  assert.equal(approvalNote({ enabled: false, approved: false, refused: "no answer" }), "not approved (no answer)");
  assert.equal(approvalNote({ enabled: false, approved: false, refused: "denied" }), "not approved (denied)");
  assert.equal(approvalNote({ enabled: false, approved: true }), null, "turned off by the user: just off");
  assert.equal(approvalNote({ enabled: true, approved: true }), null);
  assert.equal(approvalNote({ enabled: true }), null, "a backend without approvals");
});

test("only a probe or watch the agent asked for is remembered once allowed", () => {
  assert.equal(remembersAllow({ tool_name: "Probe", source: "prompt" }), true);
  assert.equal(remembersAllow({ tool_name: "Probe", source: "request" }), false);
  assert.equal(remembersAllow({ tool_name: "Bash", source: "prompt" }), false);
});
