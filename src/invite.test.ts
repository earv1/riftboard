import assert from "node:assert/strict";
import {
  inviteEndedText,
  inviteMakerText,
  inviteOpensText,
  inviteTimeLeft,
  inviteUnansweredText,
  shareInviteActivated,
  shareInviteResult,
  shareInviteRevoked,
  type ShareInvite,
} from "./invite.ts";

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

Deno.test("shareInviteResult — only the latest make's result replaces the shown invite", () => {
  const draft: ShareInvite = { kind: "draft", link: "L2", id: "i2", expiresMs: 2 };
  assert.deepEqual(shareInviteResult({ kind: "making", seq: 2 }, 2, draft), draft);
  // An earlier make resolving late, after a later one started:
  assert.deepEqual(shareInviteResult({ kind: "making", seq: 2 }, 1, { kind: "draft", link: "L1", id: "i1", expiresMs: 1 }), { kind: "making", seq: 2 });
  // …or after the later one landed, or after a revoke:
  assert.deepEqual(shareInviteResult(draft, 1, { kind: "error", error: "x" }), draft);
  assert.deepEqual(shareInviteResult({ kind: "revoked" }, 2, draft), { kind: "revoked" });
});

Deno.test("shareInviteRevoked — an invite with the given id is revoked; another is kept", () => {
  assert.deepEqual(shareInviteRevoked({ kind: "draft", link: "L", id: "a", expiresMs: 5 }, "a"), { kind: "revoked" });
  assert.deepEqual(shareInviteRevoked({ kind: "active", link: "L", id: "a", expiresMs: 5 }, "a"), { kind: "revoked" });
  assert.deepEqual(shareInviteRevoked({ kind: "draft", link: "L", id: "b", expiresMs: 5 }, "a"), { kind: "draft", link: "L", id: "b", expiresMs: 5 });
  assert.deepEqual(shareInviteRevoked({ kind: "making", seq: 3 }, "a"), { kind: "making", seq: 3 });
  assert.deepEqual(shareInviteRevoked({ kind: "error", error: "e" }, "a"), { kind: "error", error: "e" });
});

Deno.test("shareInviteActivated — a matching draft becomes active; others are unchanged", () => {
  assert.deepEqual(
    shareInviteActivated({ kind: "draft", link: "L", id: "a", expiresMs: 5 }, "a"),
    { kind: "active", link: "L", id: "a", expiresMs: 5 },
  );
  assert.deepEqual(
    shareInviteActivated({ kind: "draft", link: "L", id: "b", expiresMs: 5 }, "a"),
    { kind: "draft", link: "L", id: "b", expiresMs: 5 },
  );
  assert.deepEqual(
    shareInviteActivated({ kind: "active", link: "L", id: "a", expiresMs: 5 }, "a"),
    { kind: "active", link: "L", id: "a", expiresMs: 5 },
  );
  assert.deepEqual(
    shareInviteActivated({ kind: "active", link: "L", id: "b", expiresMs: 5 }, "a"),
    { kind: "active", link: "L", id: "b", expiresMs: 5 },
  );
});

Deno.test("inviteOpensText — board, unlabelled invite link, card title or card id", () => {
  assert.equal(inviteOpensText({ target: null, title: "Alpha" }), "Board");
  assert.equal(inviteOpensText({ target: null, title: "" }), "Invite link");
  assert.equal(inviteOpensText({ target: "tk_1", title: "Fix it" }), "Card “Fix it”");
  assert.equal(inviteOpensText({ target: "tk_1", title: "" }), "Card “tk_1”");
});

Deno.test("inviteMakerText — you, signed name with shortened device id, or shortened device id", () => {
  assert.equal(inviteMakerText({ mine: true, byName: "", by: "" }), "You");
  assert.equal(inviteMakerText({ mine: false, byName: "Ann", by: "0123abcd..." }), "Ann (Device 0123abcd…)");
  assert.equal(inviteMakerText({ mine: false, byName: "", by: "0123abcdef..." }), "Device 0123abcd…");
});

Deno.test("inviteUnansweredText — null with peers or before 120s, hint once 120s passed with no peer", () => {
  assert.equal(inviteUnansweredText(1, 0, 1_000_000), null);
  assert.equal(inviteUnansweredText(0, 10_000, 10_000 + 119_999), null);
  assert.equal(
    inviteUnansweredText(0, 10_000, 10_000 + 120_000),
    "No owner device has picked up this link yet. If the owner has the board open, the link may not be active — ask them to copy a new one.",
  );
});
