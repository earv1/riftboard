import assert from "node:assert/strict";
import { inviteRequester } from "./inviteRequest.ts";

/** A fake lib whose requests settle when the test says, logging what the requester did. */
function fakeLib() {
  const log: string[] = [];
  const pending: { link: string; resolve: () => void; reject: (e: unknown) => void }[] = [];
  const lib = {
    request: (link: string, _name: string) =>
      new Promise<string>((resolve, reject) => {
        log.push(`request ${link}`);
        pending.push({ link, resolve: () => resolve("1234 5678"), reject });
      }),
    cancel: () => void log.push("cancel"),
  };
  return { lib, log, pending };
}
const tick = () => new Promise((r) => setTimeout(r, 0));

Deno.test("inviteRequester — a request that's up while its route asks: asked, never cancelled", async () => {
  const { lib, log, pending } = fakeLib();
  const ask = inviteRequester(lib);
  const done = ask("L1", "me", { asking: () => true, asked: () => log.push("asked"), failed: () => log.push("failed") });
  await tick();
  pending[0].resolve();
  await done;
  assert.deepEqual(log, ["request L1", "asked"]);
});

Deno.test("inviteRequester — a request that's up after its route moved on is cancelled", async () => {
  const { lib, log, pending } = fakeLib();
  const ask = inviteRequester(lib);
  let asking = true;
  const done = ask("L1", "me", { asking: () => asking, asked: () => log.push("asked"), failed: () => log.push("failed") });
  await tick();
  asking = false;
  pending[0].resolve();
  await done;
  assert.deepEqual(log, ["request L1", "cancel"]);
});

Deno.test("inviteRequester — a refused request: failed while its route asks, nothing once it moved on", async () => {
  const { lib, log, pending } = fakeLib();
  const ask = inviteRequester(lib);
  let asking = true;
  const hooks = { asking: () => asking, asked: () => log.push("asked"), failed: (e: unknown) => log.push(`failed ${e}`) };
  const first = ask("L1", "me", hooks);
  await tick();
  pending[0].reject("no endpoint");
  await first;
  const second = ask("L2", "me", hooks);
  await tick();
  asking = false;
  pending[1].reject("no endpoint");
  await second;
  assert.deepEqual(log, ["request L1", "failed no endpoint", "request L2"]);
});

Deno.test("inviteRequester — requests never overlap; one whose route moved on before its turn never starts", async () => {
  const { lib, log, pending } = fakeLib();
  const ask = inviteRequester(lib);
  let route = 1;
  const hooks = (r: number) => ({ asking: () => route === r, asked: () => log.push(`asked ${r}`), failed: () => log.push(`failed ${r}`) });
  const first = ask("L1", "me", hooks(1));
  await tick();
  route = 2;
  const second = ask("L2", "me", hooks(2));
  route = 3;
  const third = ask("L3", "me", hooks(3));
  await tick();
  assert.deepEqual(log, ["request L1"]); // L2 and L3 wait for L1 to settle
  pending[0].resolve();
  await first;
  await second;
  await tick();
  assert.deepEqual(log, ["request L1", "cancel", "request L3"]); // L1's route moved on; L2's never asked
  pending[1].resolve();
  await third;
  assert.deepEqual(log, ["request L1", "cancel", "request L3", "asked 3"]);
});
