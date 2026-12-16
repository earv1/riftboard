import assert from "node:assert/strict";
import { inviteEndedText, inviteTimeLeft } from "./invite.ts";

Deno.test("inviteTimeLeft — whole hours, then minutes, then expiring", () => {
  const now = 1_000_000;
  const h = 3_600_000;
  assert.equal(inviteTimeLeft(now + 24 * h, now), "24 h left");
  assert.equal(inviteTimeLeft(now + 23 * h + 59 * 60_000, now), "23 h left");
  assert.equal(inviteTimeLeft(now + h, now), "1 h left");
  assert.equal(inviteTimeLeft(now + h - 1, now), "59 min left");
  assert.equal(inviteTimeLeft(now + 60_000, now), "1 min left");
  assert.equal(inviteTimeLeft(now + 59_999, now), "expiring");
  assert.equal(inviteTimeLeft(now - 5, now), "expiring");
});

Deno.test("inviteEndedText — expired, revoked and denied; nothing while waiting or once approved", () => {
  assert.equal(inviteEndedText({ state: "expired" }), "This invite has expired — ask the owner for a new one");
  assert.equal(inviteEndedText({ state: "revoked" }), "This invite was revoked — ask the owner for a new one");
  assert.equal(inviteEndedText({ state: "denied", by: "Ann's laptop" }), "Ann's laptop declined your request — ask the owner if that was a mistake");
  assert.equal(inviteEndedText({ state: "denied", by: "" }), "The owner declined your request — ask the owner if that was a mistake");
  assert.equal(inviteEndedText({ state: "waiting" }), null);
  assert.equal(inviteEndedText({ state: "approved", by: "x" }), null);
  assert.equal(inviteEndedText({ state: "idle" }), null);
});
