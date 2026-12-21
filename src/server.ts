// Pure helpers for the on-demand board server UI in the Share dialog.
// Local server config (WAKE_URL + ADMIN_TOKEN) stays strictly in device-local
// storage and is never written to synced board files.

export const SERVER_CONFIG_KEY = "riftboard:server-config";
const MAX_SERVER_URL_LEN = 256;

export type SavedServerConfig = {
  wakeUrl: string;
  adminToken: string;
};

export type ServerHeadCheck = "up_to_date" | "needs_wake" | "pending_no_change" | "unavailable";

type StorageLike = Pick<Storage, "getItem" | "setItem" | "removeItem">;

/** Normalize a pasted server URL so it targets `/wake` (trimming spaces and trailing `/`). */
export function normalizeWakeUrl(raw: string): string {
  const trimmed = raw.trim().replace(/\/+$/, "");
  if (!trimmed) return "";
  return trimmed.endsWith("/wake") ? trimmed : `${trimmed}/wake`;
}

/** Whether a page hostname allows local development `http://` server URLs. */
export function isLocalDevHost(hostname: string): boolean {
  const h = hostname.trim().toLowerCase();
  return h === "localhost" || h === "127.0.0.1" || h === "::1" || h === "[::1]";
}

/** Validate the Share -> Add server form fields; returns an error message or `null` if valid. */
export function validateServerForm(wakeUrl: string, adminToken: string, allowDev = false): string | null {
  const trimmedUrl = wakeUrl.trim();
  if (!trimmedUrl) return "Enter the board server URL.";
  const normalized = normalizeWakeUrl(trimmedUrl);
  if (normalized.length > MAX_SERVER_URL_LEN) {
    return `Server URL must be at most ${MAX_SERVER_URL_LEN} characters.`;
  }
  let parsed: URL;
  try {
    parsed = new URL(normalized);
  } catch {
    return "Enter a valid server URL (e.g. https://server.example.com/wake).";
  }
  const schemeOk = parsed.protocol === "https:" || (allowDev && parsed.protocol === "http:");
  if (!schemeOk) {
    return "Server URL must start with https://.";
  }
  if (parsed.username || parsed.password) {
    return "Server URL must not include credentials.";
  }
  if (parsed.search || parsed.hash) {
    return "Server URL must not include a query string or fragment.";
  }
  if (!parsed.hostname) {
    return "Server URL must include a host.";
  }
  if (!adminToken.trim()) {
    return "Enter the server admin token.";
  }
  return null;
}

/** Load the operator's locally saved server URL and admin token (never synced). */
export function loadSavedServerConfig(storage: StorageLike | null | undefined): SavedServerConfig {
  if (!storage) return { wakeUrl: "", adminToken: "" };
  try {
    const raw = storage.getItem(SERVER_CONFIG_KEY);
    if (!raw) return { wakeUrl: "", adminToken: "" };
    const parsed = JSON.parse(raw);
    if (!parsed || typeof parsed !== "object") return { wakeUrl: "", adminToken: "" };
    return {
      wakeUrl: typeof parsed.wakeUrl === "string" ? parsed.wakeUrl : "",
      adminToken: typeof parsed.adminToken === "string" ? parsed.adminToken : "",
    };
  } catch {
    return { wakeUrl: "", adminToken: "" };
  }
}

/** Persist the operator's server URL and admin token in device-local storage only. */
export function saveServerConfig(storage: StorageLike | null | undefined, cfg: SavedServerConfig): void {
  if (!storage) return;
  try {
    storage.setItem(
      SERVER_CONFIG_KEY,
      JSON.stringify({
        wakeUrl: cfg.wakeUrl.trim(),
        adminToken: cfg.adminToken.trim(),
      }),
    );
  } catch {
    // Private browsing / quota errors should not break server setup.
  }
}

/** Extract a concise display host (`host[:port]`) from a configured server URL. */
export function serverDisplayHost(wakeUrl: string | null | undefined): string {
  if (!wakeUrl) return "";
  try {
    return new URL(wakeUrl).host;
  } catch {
    return wakeUrl;
  }
}

/** Format a server sync timestamp and head-check state for the Share status badge. */
export function formatServerSynced(
  lastSyncedMs: number | null | undefined,
  nowMs: number,
  headCheck?: ServerHeadCheck | null,
): string {
  if (typeof lastSyncedMs === "number" && Number.isFinite(lastSyncedMs) && lastSyncedMs > 0) {
    const deltaMs = Math.max(0, nowMs - lastSyncedMs);
    if (deltaMs < 60_000) return "Server synced just now";
    const mins = Math.floor(deltaMs / 60_000);
    if (mins < 60) return `Server synced ${mins}m ago`;
    const hours = Math.floor(mins / 60);
    if (hours < 24) return `Server synced ${hours}h ago`;
    const days = Math.floor(hours / 24);
    return `Server synced ${days}d ago`;
  }
  if (headCheck === "needs_wake") return "Server syncing soon";
  if (headCheck === "unavailable") return "Server status unavailable";
  return "Server not synced yet";
}

/** Match a pasted full 64-hex device ID against pending access requests during inbox overflow. */
export function findMatchingOverflowRequest<T extends { device: string }>(
  pending: readonly T[],
  rawDeviceId: string,
): T | null {
  const normalized = rawDeviceId.trim().toLowerCase();
  if (!/^[0-9a-f]{64}$/.test(normalized)) return null;
  return pending.find((req) => req.device.toLowerCase() === normalized) ?? null;
}

/** Resolve the admin token for removing the active board server, avoiding cross-server token leaks. */
export function resolveRemoveAdminToken(
  activeWakeUrl: string | null | undefined,
  inputWakeUrl: string,
  inputToken: string,
  saved: SavedServerConfig,
): string | undefined {
  const active = normalizeWakeUrl(activeWakeUrl ?? "");
  if (!active) return undefined;
  const typedToken = inputToken.trim();
  if (typedToken && normalizeWakeUrl(inputWakeUrl) === active) {
    return typedToken;
  }
  const savedToken = saved.adminToken.trim();
  if (savedToken && normalizeWakeUrl(saved.wakeUrl) === active) {
    return savedToken;
  }
  return undefined;
}
