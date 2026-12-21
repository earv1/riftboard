import { assertEquals } from "jsr:@std/assert";
import {
  findMatchingOverflowRequest,
  formatServerSynced,
  isLocalDevHost,
  loadSavedServerConfig,
  normalizeWakeUrl,
  resolveRemoveAdminToken,
  saveServerConfig,
  SERVER_CONFIG_KEY,
  serverDisplayHost,
  validateServerForm,
} from "./server.ts";

function memoryStorage() {
  const map = new Map<string, string>();
  return {
    getItem: (k: string) => map.get(k) ?? null,
    setItem: (k: string, v: string) => {
      map.set(k, v);
    },
    removeItem: (k: string) => {
      map.delete(k);
    },
  };
}

Deno.test("normalizeWakeUrl appends /wake once and trims slashes", () => {
  assertEquals(normalizeWakeUrl("https://srv.example.com"), "https://srv.example.com/wake");
  assertEquals(normalizeWakeUrl("https://srv.example.com/"), "https://srv.example.com/wake");
  assertEquals(normalizeWakeUrl("  https://srv.example.com/wake/  "), "https://srv.example.com/wake");
  assertEquals(normalizeWakeUrl(""), "");
});

Deno.test("validateServerForm enforces https (unless allowDev), clean URL, and non-empty token", () => {
  assertEquals(validateServerForm("https://srv.example.com", "a".repeat(32)), null);
  assertEquals(validateServerForm("https://srv.example.com/wake", "tok"), null);
  assertEquals(validateServerForm("", "tok"), "Enter the board server URL.");
  assertEquals(validateServerForm("http://srv.example.com/wake", "tok", false), "Server URL must start with https://.");
  assertEquals(validateServerForm("http://127.0.0.1:8080/wake", "tok", true), null);
  assertEquals(
    validateServerForm("https://user:pass@srv.example.com/wake", "tok"),
    "Server URL must not include credentials.",
  );
  assertEquals(
    validateServerForm("https://srv.example.com/wake?x=1", "tok"),
    "Server URL must not include a query string or fragment.",
  );
  assertEquals(validateServerForm("https://srv.example.com/wake", "   "), "Enter the server admin token.");
  assertEquals(isLocalDevHost("localhost"), true);
  assertEquals(isLocalDevHost("127.0.0.1"), true);
  assertEquals(isLocalDevHost("riftboard.example.com"), false);
});

Deno.test("loadSavedServerConfig and saveServerConfig round-trip locally and survive corrupt JSON", () => {
  const store = memoryStorage();
  assertEquals(loadSavedServerConfig(store), { wakeUrl: "", adminToken: "" });

  saveServerConfig(store, { wakeUrl: " https://srv.example.com/wake ", adminToken: " secret-token " });
  assertEquals(loadSavedServerConfig(store), {
    wakeUrl: "https://srv.example.com/wake",
    adminToken: "secret-token",
  });

  store.setItem(SERVER_CONFIG_KEY, "{not-json");
  assertEquals(loadSavedServerConfig(store), { wakeUrl: "", adminToken: "" });
});

Deno.test("formatServerSynced formats relative ages and fallback head states", () => {
  const now = 1_766_000_000_000;
  assertEquals(formatServerSynced(now - 5_000, now, "up_to_date"), "Server synced just now");
  assertEquals(formatServerSynced(now - 3 * 60_000, now, "up_to_date"), "Server synced 3m ago");
  assertEquals(formatServerSynced(now - 2 * 3_600_000, now, "up_to_date"), "Server synced 2h ago");
  assertEquals(formatServerSynced(now - 3 * 86_400_000, now, "up_to_date"), "Server synced 3d ago");
  assertEquals(formatServerSynced(null, now, "needs_wake"), "Server syncing soon");
  assertEquals(formatServerSynced(null, now, "unavailable"), "Server status unavailable");
  assertEquals(formatServerSynced(null, now, null), "Server not synced yet");
  assertEquals(serverDisplayHost("https://srv.example.com:8443/wake"), "srv.example.com:8443");
});

Deno.test("findMatchingOverflowRequest requires an exact 64-hex pending device id", () => {
  const fullA = "a".repeat(64);
  const fullB = "b".repeat(64);
  const pending = [{ device: fullA, name: "Alice" }, { device: fullB, name: "Bob" }];
  assertEquals(findMatchingOverflowRequest(pending, fullA.slice(0, 8)), null);
  assertEquals(findMatchingOverflowRequest(pending, "c".repeat(64)), null);
  assertEquals(findMatchingOverflowRequest(pending, `  ${fullB.toUpperCase()}  `), pending[1]);
});

Deno.test("resolveRemoveAdminToken only returns a token matching the active server URL", () => {
  const savedA = { wakeUrl: "https://srv-a.example.com/wake", adminToken: "tok-a" };
  const savedB = { wakeUrl: "https://srv-b.example.com/wake", adminToken: "tok-b" };

  // Matching input URL (with normalization) takes precedence.
  assertEquals(
    resolveRemoveAdminToken("https://srv-a.example.com/wake", "https://srv-a.example.com/", " typed-a ", savedA),
    "typed-a",
  );

  // Matching saved URL is used when input is empty.
  assertEquals(
    resolveRemoveAdminToken("https://srv-a.example.com/wake", "", "", savedA),
    "tok-a",
  );

  // Mismatched saved URL must not leak another server's admin token.
  assertEquals(
    resolveRemoveAdminToken("https://srv-a.example.com/wake", "", "", savedB),
    undefined,
  );

  // Mismatched input URL must not leak typed token for another server.
  assertEquals(
    resolveRemoveAdminToken("https://srv-a.example.com/wake", "https://srv-b.example.com/wake", "typed-b", savedB),
    undefined,
  );

  // Empty or missing active server URL returns undefined.
  assertEquals(resolveRemoveAdminToken("", "https://srv-a.example.com/wake", "typed-a", savedA), undefined);
  assertEquals(resolveRemoveAdminToken(null, "", "", savedA), undefined);
  assertEquals(resolveRemoveAdminToken(undefined, "", "", savedA), undefined);
});
