import assert from "node:assert/strict";
import { inviteEndedText, inviteTimeLeft, shareInviteResult, shareInviteRevoked, shownName, type ShareInvite } from "./invite.ts";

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

Deno.test("shownName — trims, drops control and bidi formatting characters, caps the length, falls back", () => {
  assert.equal(shownName("  Ann's laptop ", "Someone"), "Ann's laptop");
  assert.equal(shownName("   ", "Someone"), "Someone");
  assert.equal(shownName(undefined, "the owner"), "the owner");
  assert.equal(shownName("\u202e\u2066\u200f", "Someone"), "Someone");
  // An override inside the name would reorder the safety code beside it: gone.
  assert.equal(shownName("Bob\u202e4321 8765", "Someone"), "Bob4321 8765");
  assert.equal(shownName("a\tb\n\nc\u0007", "Someone"), "a b c");
  const long = shownName("x".repeat(100), "Someone");
  assert.equal([...long].length, 64);
  assert.ok(long.endsWith("…"));
  assert.equal(shownName("é".repeat(64), "Someone"), "é".repeat(64));
});

Deno.test("inviteEndedText — a denier's name is shown as shownName shows it", () => {
  assert.equal(inviteEndedText({ state: "denied", by: "  " }), "The owner declined your request — ask the owner if that was a mistake");
  assert.equal(inviteEndedText({ state: "denied", by: "Eve\u202e" }), "Eve declined your request — ask the owner if that was a mistake");
});

Deno.test("shareInviteResult — only the latest make's result replaces the shown invite", () => {
  const made: ShareInvite = { kind: "made", link: "L2", expiresMs: 2 };
  assert.deepEqual(shareInviteResult({ kind: "making", seq: 2 }, 2, made), made);
  // An earlier make resolving late, after a later one started:
  assert.deepEqual(shareInviteResult({ kind: "making", seq: 2 }, 1, { kind: "made", link: "L1", expiresMs: 1 }), { kind: "making", seq: 2 });
  // …or after the later one landed, or after a revoke:
  assert.deepEqual(shareInviteResult(made, 1, { kind: "error", error: "x" }), made);
  assert.deepEqual(shareInviteResult({ kind: "revoked" }, 2, made), { kind: "revoked" });
});

Deno.test("shareInviteRevoked — the shown invite, or one still being made, is revoked; another is kept", () => {
  assert.deepEqual(shareInviteRevoked({ kind: "made", link: "L", expiresMs: 5 }, 5), { kind: "revoked" });
  assert.deepEqual(shareInviteRevoked({ kind: "making", seq: 3 }, 5), { kind: "revoked" });
  assert.deepEqual(shareInviteRevoked({ kind: "made", link: "L", expiresMs: 6 }, 5), { kind: "made", link: "L", expiresMs: 6 });
  assert.deepEqual(shareInviteRevoked({ kind: "error", error: "e" }, 5), { kind: "error", error: "e" });
  // A revoke while making, then that make's late result: still revoked.
  assert.deepEqual(shareInviteResult(shareInviteRevoked({ kind: "making", seq: 3 }, 5), 3, { kind: "made", link: "L", expiresMs: 5 }), { kind: "revoked" });
});
