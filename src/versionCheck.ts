// Client-side check for a newer deployed riftboard bundle (tk_6edfabca).
// Compares the running bundle's baked build id against `version.json` next to index.html,
// fetched with `cache: "no-store"` on focus/visibility and a slow interval. Never reloads
// automatically — the UI shows a reload bar and only reloads on user click.

declare const __RIFTBOARD_BUILD_ID__: string | undefined;

export type VersionManifest = {
  buildId: string;
  commit?: string;
};

export type ProtocolMismatch = {
  theirs: number;
  ours: number;
};

export const VERSION_CHECK_INTERVAL_MS = 10 * 60 * 1000;
export const VERSION_CHECK_MIN_GAP_MS = 10_000;

/** The build id baked into this bundle at build time (empty outside Vite). */
export function currentBuildId(): string {
  return typeof __RIFTBOARD_BUILD_ID__ === "string" ? __RIFTBOARD_BUILD_ID__.trim() : "";
}

/** Resolve `version.json` against Vite's `BASE_URL` so both `/` and `/riftboard/` work. */
export function versionManifestUrl(baseUrl?: string): string {
  const raw = baseUrl ?? ((import.meta as { env?: Record<string, string | undefined> }).env?.BASE_URL ?? "/");
  const trimmed = raw.trim() || "/";
  return `${trimmed.endsWith("/") ? trimmed : `${trimmed}/`}version.json`;
}

/** Parse the body of `version.json`; returns null for missing, malformed, or empty buildId. */
export function parseVersionManifest(text: string | null): VersionManifest | null {
  if (text === null) return null;
  let parsed: unknown;
  try {
    parsed = JSON.parse(text);
  } catch {
    return null;
  }
  if (typeof parsed !== "object" || parsed === null) return null;
  const rawId = (parsed as { buildId?: unknown }).buildId;
  if (typeof rawId !== "string" || !rawId.trim()) return null;
  const rawCommit = (parsed as { commit?: unknown }).commit;
  const commit = typeof rawCommit === "string" && rawCommit.trim() ? rawCommit.trim() : undefined;
  return commit ? { buildId: rawId.trim(), commit } : { buildId: rawId.trim() };
}

/** True when both ids are non-empty and the deployed manifest differs from this bundle. */
export function isNewerBuildAvailable(runningBuildId: string, remoteBuildId: string | null): boolean {
  const current = runningBuildId.trim();
  const remote = remoteBuildId?.trim() ?? "";
  if (!current || !remote) return false;
  return current !== remote;
}

/** True when a peer announced a strictly newer riftpipe protocol version than this client. */
export function isPeerNewer(m: ProtocolMismatch | null): boolean {
  return m !== null && m.theirs >= 0 && m.ours >= 0 && m.theirs > m.ours;
}

/** True when a peer announced a strictly older riftpipe protocol version than this client. */
export function isPeerOlder(m: ProtocolMismatch | null): boolean {
  return m !== null && m.theirs >= 0 && m.ours >= 0 && m.theirs < m.ours;
}

export type VersionCheckerOptions = {
  runningBuildId?: string;
  url?: string;
  minGapMs?: number;
  fetchFn?: typeof fetch;
  now?: () => number;
  onUpdate: (manifest: VersionManifest) => void;
};

/**
 * Create a throttled, deduplicated checker for `version.json`.
 * Returns `check()`, which resolves to true if a newer build was detected.
 */
export function createVersionChecker(opts: VersionCheckerOptions): {
  check: () => Promise<boolean>;
} {
  const running = (opts.runningBuildId ?? currentBuildId()).trim();
  const url = opts.url ?? versionManifestUrl();
  const minGapMs = opts.minGapMs ?? VERSION_CHECK_MIN_GAP_MS;
  const fetchFn = opts.fetchFn ?? fetch;
  const now = opts.now ?? (() => Date.now());

  let inFlight: Promise<boolean> | null = null;
  let lastCheckAt = -Infinity;
  let detected = false;

  const check = (): Promise<boolean> => {
    if (!running || detected) return Promise.resolve(detected);
    if (inFlight) return inFlight;
    const t = now();
    if (t - lastCheckAt < minGapMs) return Promise.resolve(false);
    lastCheckAt = t;

    inFlight = (async () => {
      try {
        const res = await fetchFn(url, { cache: "no-store" });
        if (!res.ok) return false;
        const manifest = parseVersionManifest(await res.text());
        if (!manifest) return false;
        if (isNewerBuildAvailable(running, manifest.buildId)) {
          detected = true;
          opts.onUpdate(manifest);
          return true;
        }
        return false;
      } catch {
        // Offline, dev server without version.json, or transient network error.
        return false;
      } finally {
        inFlight = null;
      }
    })();

    return inFlight;
  };

  return { check };
}

/**
 * Watch for a newer deployed build on window focus, visibilitychange (when visible),
 * and a periodic interval (~10 min). Returns a cleanup function.
 */
export function startVersionCheck(
  onUpdate: (manifest: VersionManifest) => void,
  opts?: {
    runningBuildId?: string;
    url?: string;
    intervalMs?: number;
    minGapMs?: number;
  },
): () => void {
  const running = (opts?.runningBuildId ?? currentBuildId()).trim();
  if (!running) return () => {};

  const { check } = createVersionChecker({
    runningBuildId: running,
    url: opts?.url,
    minGapMs: opts?.minGapMs,
    onUpdate,
  });

  const onFocus = () => {
    void check();
  };
  const onVisibility = () => {
    if (document.visibilityState === "visible") void check();
  };

  window.addEventListener("focus", onFocus);
  document.addEventListener("visibilitychange", onVisibility);
  const timer = window.setInterval(() => {
    if (document.visibilityState !== "hidden") void check();
  }, opts?.intervalMs ?? VERSION_CHECK_INTERVAL_MS);

  return () => {
    window.removeEventListener("focus", onFocus);
    document.removeEventListener("visibilitychange", onVisibility);
    window.clearInterval(timer);
  };
}
