import {
  createVersionChecker,
  isNewerBuildAvailable,
  isPeerNewer,
  isPeerOlder,
  parseVersionManifest,
  versionManifestUrl,
  type VersionManifest,
} from "./versionCheck.ts";

function assertEq<T>(actual: T, expected: T, label: string): void {
  const a = JSON.stringify(actual);
  const e = JSON.stringify(expected);
  if (a !== e) throw new Error(`${label}: expected ${e}, got ${a}`);
}

Deno.test("versionManifestUrl respects BASE_URL", () => {
  assertEq(versionManifestUrl("/"), "/version.json", "root base");
  assertEq(versionManifestUrl("/riftboard/"), "/riftboard/version.json", "pages base with slash");
  assertEq(versionManifestUrl("/riftboard"), "/riftboard/version.json", "pages base without slash");
  assertEq(versionManifestUrl(""), "/version.json", "empty base");
});

Deno.test("parseVersionManifest validates json and buildId", () => {
  assertEq(parseVersionManifest(null), null, "null");
  assertEq(parseVersionManifest(""), null, "empty");
  assertEq(parseVersionManifest("<html>404</html>"), null, "html");
  assertEq(parseVersionManifest("{}"), null, "missing buildId");
  assertEq(parseVersionManifest('{"buildId": "   "}'), null, "blank buildId");
  assertEq(
    parseVersionManifest('{"buildId": "42-abc1234", "commit": "abc1234"}'),
    { buildId: "42-abc1234", commit: "abc1234" },
    "valid manifest",
  );
  assertEq(
    parseVersionManifest('{"buildId": "42-abc1234"}'),
    { buildId: "42-abc1234" },
    "valid without commit",
  );
});

Deno.test("isNewerBuildAvailable compares non-empty buildIds", () => {
  assertEq(isNewerBuildAvailable("", "new"), false, "empty running");
  assertEq(isNewerBuildAvailable("old", null), false, "null remote");
  assertEq(isNewerBuildAvailable("old", ""), false, "empty remote");
  assertEq(isNewerBuildAvailable("42-abc", "42-abc"), false, "same build");
  assertEq(isNewerBuildAvailable("42-abc", "43-def"), true, "different build");
});

Deno.test("isPeerNewer and isPeerOlder classify protocol mismatches", () => {
  assertEq(isPeerNewer(null), false, "null newer");
  assertEq(isPeerOlder(null), false, "null older");
  assertEq(isPeerNewer({ theirs: 2, ours: 1 }), true, "theirs > ours");
  assertEq(isPeerOlder({ theirs: 2, ours: 1 }), false, "theirs > ours not older");
  assertEq(isPeerNewer({ theirs: 1, ours: 2 }), false, "theirs < ours not newer");
  assertEq(isPeerOlder({ theirs: 1, ours: 2 }), true, "theirs < ours");
  assertEq(isPeerNewer({ theirs: -1, ours: -1 }), false, "unknown mismatch newer");
  assertEq(isPeerOlder({ theirs: -1, ours: -1 }), false, "unknown mismatch older");
});

Deno.test("createVersionChecker fetches with no-store, throttles, and notifies once", async () => {
  let clock = 100_000;
  let calls = 0;
  let lastInit: RequestInit | undefined;
  let body = '{"buildId": "1-aaa", "commit": "aaa"}';
  const updates: VersionManifest[] = [];

  const checker = createVersionChecker({
    runningBuildId: "1-aaa",
    url: "/riftboard/version.json",
    minGapMs: 5_000,
    now: () => clock,
    fetchFn: (_input, init) => {
      calls++;
      lastInit = init;
      return Promise.resolve(new Response(body, { status: 200 }));
    },
    onUpdate: (m) => updates.push(m),
  });

  // First check: same buildId.
  assertEq(await checker.check(), false, "same build");
  assertEq(calls, 1, "one fetch");
  assertEq(lastInit?.cache, "no-store", "no-store cache mode");

  // Rapid second check within minGapMs is throttled.
  clock += 1_000;
  body = '{"buildId": "2-bbb", "commit": "bbb"}';
  assertEq(await checker.check(), false, "throttled");
  assertEq(calls, 1, "still one fetch");

  // After minGapMs, check detects the new buildId.
  clock += 5_000;
  assertEq(await checker.check(), true, "detected update");
  assertEq(calls, 2, "two fetches");
  assertEq(updates.length, 1, "notified once");
  assertEq(updates[0].buildId, "2-bbb", "new buildId");

  // Further checks after detection don't re-fetch.
  clock += 60_000;
  assertEq(await checker.check(), true, "remains detected");
  assertEq(calls, 2, "no further fetches");
});

Deno.test("createVersionChecker ignores network errors and 404s", async () => {
  let clock = 100_000;
  const updates: VersionManifest[] = [];

  const checker404 = createVersionChecker({
    runningBuildId: "dev",
    minGapMs: 1_000,
    now: () => clock,
    fetchFn: () => Promise.resolve(new Response("not found", { status: 404 })),
    onUpdate: (m) => updates.push(m),
  });
  assertEq(await checker404.check(), false, "404 ignored");

  const checkerErr = createVersionChecker({
    runningBuildId: "1-aaa",
    minGapMs: 1_000,
    now: () => clock,
    fetchFn: () => Promise.reject(new Error("offline")),
    onUpdate: (m) => updates.push(m),
  });
  assertEq(await checkerErr.check(), false, "network error ignored");
  assertEq(updates.length, 0, "no updates");
});
