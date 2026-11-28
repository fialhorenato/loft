import { test } from "node:test";
import assert from "node:assert/strict";
import { fmtDays, fmtQuiet } from "../src/lib/format.ts";

test("fmtDays says Every day for all seven and leaves other ranges alone", () => {
  assert.equal(fmtDays([0, 1, 2, 3, 4, 5, 6]), "Every day");
  assert.equal(fmtDays([0, 1, 2, 3, 4]), "Mon–Fri");
  assert.equal(fmtDays([0, 2, 3, 4]), "Mon, Wed–Fri");
  assert.equal(fmtDays([5]), "Sat");
  assert.equal(fmtQuiet([{ days: [0, 1, 2, 3, 4, 5, 6], start: "09:00", end: "17:00" }]), "Works every day 09:00–17:00");
});

test("fmtQuiet lowercases Every day in each window", () => {
  const all = [0, 1, 2, 3, 4, 5, 6];
  assert.equal(fmtQuiet([{ days: all, start: "09:00", end: "12:00" }, { days: all, start: "14:00", end: "17:00" }]), "Works every day 09:00–12:00; every day 14:00–17:00");
});

test("fmtQuiet says when the agent works, or that it never wakes", () => {
  assert.equal(fmtQuiet([{ days: [0, 1, 2, 3, 4], start: "09:00", end: "17:00" }, { days: [5, 6], start: "00:00", end: "00:00" }]), "Works Mon–Fri 09:00–17:00; Sat, Sun all day");
  assert.equal(fmtQuiet([{ days: [], start: "00:00", end: "00:00" }]), "Never wakes on its own");
  assert.equal(fmtQuiet([{ days: [], start: "00:00", end: "00:00" }, { days: [0], start: "09:00", end: "17:00" }]), "Works Mon 09:00–17:00");
});
