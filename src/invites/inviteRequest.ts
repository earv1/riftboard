// This page's requests through invite links, one at a time (App.tsx `startInvite`). riftpipe's `requestInvite`
// records its request only once the page's endpoint is bound and the invite's channel joined, so a cancel before
// then is a no-op and the request goes on asking. Each request here starts once the last one settled, only if
// its route is still asking, and is cancelled when it settles after the route moved on.

/** What a request needs from the lib (`api.ts` `invites`). */
export type InviteRequestLib = {
  request: (link: string, name: string) => Promise<string>;
  cancel: () => void;
};

/** What happens to one request: `asking()` says whether its route still asks; `asked()` runs once it's up,
 *  `failed(e)` when it was refused while its route still asks. */
export type InviteRequestHooks = { asking: () => boolean; asked: () => void; failed: (e: unknown) => void };

/** A function that asks through invite `link` as `name`, in turn; it resolves once that request settled. */
export function inviteRequester(lib: InviteRequestLib): (link: string, name: string, hooks: InviteRequestHooks) => Promise<void> {
  let last: Promise<void> = Promise.resolve();
  return (link, name, hooks) => {
    const run = last.then(async () => {
      if (!hooks.asking()) return;
      try {
        await lib.request(link, name);
      } catch (e) {
        if (hooks.asking()) hooks.failed(e);
        return;
      }
      if (hooks.asking()) hooks.asked();
      else lib.cancel();
    });
    last = run;
    return run;
  };
}
