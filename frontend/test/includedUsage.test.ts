import { test } from "node:test";
import assert from "node:assert/strict";
import { dollarsText, limitLine, monthName, parseMinutes, percentText, planLabel, resetLine, usageLine, usagePercent, usageTone } from "../src/lib/includedUsage.ts";

test("the percent of the Included usage", () => {
  assert.equal(usagePercent(700, 1000), 70);
  assert.equal(usagePercent(700, 0), 0);
  assert.equal(percentText(0.4), "<1");
  assert.equal(percentText(0), "0");
  assert.equal(percentText(71.4), "71");
});

test("the bar turns at the warning lines", () => {
  assert.equal(usageTone(69.9), "bg-good");
  assert.equal(usageTone(70), "bg-warn");
  assert.equal(usageTone(89.9), "bg-warn");
  assert.equal(usageTone(90), "bg-bad");
  assert.equal(usageTone(140), "bg-bad");
});

test("an other plan takes whole minutes from 1 to 1,000,000", () => {
  assert.equal(parseMinutes("3000"), 3000);
  assert.equal(parseMinutes(" 3,000 "), 3000);
  assert.equal(parseMinutes("1000000"), 1_000_000);
  assert.equal(parseMinutes("1000001"), undefined);
  assert.equal(parseMinutes(""), undefined);
  assert.equal(parseMinutes("0"), undefined);
  assert.equal(parseMinutes("-5"), undefined);
  assert.equal(parseMinutes("lots"), undefined);
});

test("minutes against the Included usage, with the dollars beside them", () => {
  assert.equal(dollarsText(18), "$18");
  assert.equal(dollarsText(12.84), "$12.84");
  assert.equal(dollarsText(300), "$300");
  assert.equal(usageLine(2140, 12.84, { minutes: 3000, dollars: 18 }), "2,140 of 3,000 min ($12.84 of $18)");
  assert.equal(planLabel("team"), "Team or Pro");
  assert.equal(planLabel("other"), "Other");
});

test("the reset in the browser's time zone, with the days left", () => {
  const reset = "2026-12-01T00:00:00Z";
  assert.equal(resetLine(reset, new Date("2026-11-29T12:00:00Z"), "UTC"), "resets Dec 1 (in 2 days)");
  assert.equal(resetLine(reset, new Date("2026-11-30T12:00:00Z"), "UTC"), "resets Dec 1 (tomorrow)");
  // In São Paulo it's 9 PM on Nov 30.
  assert.equal(resetLine(reset, new Date("2026-11-29T12:00:00Z"), "America/Sao_Paulo"), "resets Nov 30, 9:00 PM (tomorrow)");
  assert.equal(resetLine(reset, new Date("2026-11-30T15:00:00Z"), "America/Sao_Paulo"), "resets Nov 30, 9:00 PM (today)");
  assert.equal(resetLine("2027-01-01T00:00:00Z", new Date("2026-12-20T00:00:00Z"), "UTC"), "resets Jan 1 (in 12 days)");
  assert.equal(resetLine("soon"), "");
});

test("a month by name", () => {
  assert.equal(monthName("2026-11"), "November 2026");
  assert.equal(monthName("soon"), "soon");
});

test("what happens once the Included usage is used up, as the org's Actions budget says", () => {
  assert.equal(limitLine({ stops: true, dollars: 0 }), "when used up, the CI stops");
  assert.equal(limitLine({ stops: false, dollars: 50 }), "when used up, GitHub charges up to $50");
  assert.equal(limitLine(null), "");
  assert.equal(limitLine(undefined), "");
});
