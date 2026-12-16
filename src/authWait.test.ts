import assert from "node:assert/strict";
import { authLogSeen, authWaitKey, endAuthWait, isAuthWaiting, startAuthWait } from "./authWait.ts";

const kv = () => {
  const m = new Map<string, string>();
  return {
    m,
    getItem: (k: string) => m.get(k) ?? null,
    setItem: (k: string, v: string) => void m.set(k, v),
    removeItem: (k: string) => void m.delete(k),
  };
};
const broken = {
  getItem: (): string | null => { throw new Error("no storage"); },
  setItem: () => { throw new Error("no storage"); },
  removeItem: () => { throw new Error("no storage"); },
};

Deno.test("startAuthWait / endAuthWait — a joined board waits until its wait ends; other boards never wait", () => {
  const s = kv();
  assert.equal(isAuthWaiting(s, "t1"), false, "a board joined before this, or this device's own");
  startAuthWait(s, "t1");
  assert.equal(s.m.get(authWaitKey("t1")), "1");
  assert.equal(authWaitKey("t1"), "riftboard:auth-wait:t1");
  assert.equal(isAuthWaiting(s, "t1"), true);
  assert.equal(isAuthWaiting(s, "t2"), false);
  endAuthWait(s, "t1");
  assert.equal(isAuthWaiting(s, "t1"), false);
});

Deno.test("authWait — no storage: nothing waits and nothing throws", () => {
  startAuthWait(broken, "t1");
  assert.equal(isAuthWaiting(broken, "t1"), false);
  endAuthWait(broken, "t1");
});

Deno.test("authLogSeen — claimed, or caught up with this board's host; another board's catch-up doesn't count", () => {
  assert.equal(authLogSeen("t1", false, undefined), false, "unclaimed so far, not caught up: the owner's log may be on its way");
  assert.equal(authLogSeen("t1", false, null), false);
  assert.equal(authLogSeen("t1", false, "t2"), false, "caught up with another board");
  assert.equal(authLogSeen("t1", true, undefined), true, "the owner's log arrived");
  assert.equal(authLogSeen("t1", false, "t1"), true, "caught up with the host and still unclaimed: it is unclaimed");
});
