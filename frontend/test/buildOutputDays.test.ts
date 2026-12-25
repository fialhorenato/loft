// Settings → Disk: build output days default to 3, idle clone days to 7, and both take only a whole number from 1 to 365.
import { test } from "node:test";
import assert from "node:assert/strict";
import { BUILD_OUTPUT_DAYS, IDLE_CLONE_DAYS, buildOutputDaysError, daysText, idleCloneDaysError } from "../src/lib/format.ts";

test("build output days default to 3, as the sweep did before the setting", () => {
  assert.equal(BUILD_OUTPUT_DAYS.default, 3);
  assert.equal(buildOutputDaysError(BUILD_OUTPUT_DAYS.default), null);
});

test("only a whole number from 1 to 365 can be saved, and the refusal says so", () => {
  for (const ok of [1, 3, 30, 365]) assert.equal(buildOutputDaysError(ok), null, String(ok));
  for (const bad of [0, -1, 1.5, 366, NaN, Infinity]) {
    assert.equal(buildOutputDaysError(bad), "Build output days must be a whole number from 1 to 365", String(bad));
  }
});

test("idle clone days default to 7 and take only a whole number from 1 to 365", () => {
  assert.equal(IDLE_CLONE_DAYS.default, 7);
  assert.equal(idleCloneDaysError(IDLE_CLONE_DAYS.default), null);
  for (const ok of [1, 14, 365]) assert.equal(idleCloneDaysError(ok), null, String(ok));
  for (const bad of [0, 2.5, 366, NaN]) {
    assert.equal(idleCloneDaysError(bad), "Idle clone days must be a whole number from 1 to 365", String(bad));
  }
});

test("the rules text names the days", () => {
  assert.equal(daysText(1), "1 day");
  assert.equal(daysText(3), "3 days");
});
