import assert from "node:assert/strict";
import test from "node:test";
import { totalCents } from "./cart.js";

test("an empty cart costs nothing", () => {
  assert.equal(totalCents([]), 0);
});

test("totals quantities at each price", () => {
  const cart = [
    { cents: 120, quantity: 3 },
    { cents: 80, quantity: 2 },
  ];
  assert.equal(totalCents(cart), 520);
});
