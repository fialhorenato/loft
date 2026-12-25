import { test } from "node:test";
import assert from "node:assert/strict";
import { newId } from "../src/lib/id.ts";

const V4 = /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/;

test("newId uses crypto.randomUUID where it exists (a secure context)", () => {
  const id = newId();
  assert.match(id, V4);
  assert.notEqual(newId(), id);
});

test("newId without crypto.randomUUID (plain http on another host) still gives a v4-shaped id, a new one each call (#1127)", () => {
  Object.defineProperty(crypto, "randomUUID", { value: undefined, configurable: true });
  try {
    assert.equal(crypto.randomUUID, undefined);
    const ids = new Set(Array.from({ length: 1000 }, () => newId()));
    assert.equal(ids.size, 1000);
    for (const id of ids) assert.match(id, V4);
  } finally {
    delete (crypto as { randomUUID?: unknown }).randomUUID;
  }
  assert.equal(typeof crypto.randomUUID, "function", "the stub is gone");
});
