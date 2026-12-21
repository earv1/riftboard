import { execSync } from "node:child_process";
import { defineConfig, searchForWorkspaceRoot, type Plugin } from "vite";
import solid from "vite-plugin-solid";

function gitShortCommit(): string {
  try {
    return execSync("git rev-parse --short HEAD", {
      encoding: "utf8",
      stdio: ["ignore", "pipe", "ignore"],
    }).trim();
  } catch {
    return "";
  }
}

function resolveBuildMeta(command: "build" | "serve"): { buildId: string; commit: string } {
  const envCommit = typeof process !== "undefined" ? process.env.RIFTBOARD_COMMIT?.trim() : "";
  const commit = envCommit || gitShortCommit() || "unknown";
  const envBuildId = typeof process !== "undefined" ? process.env.RIFTBOARD_BUILD_ID?.trim() : "";
  if (envBuildId) return { buildId: envBuildId, commit };
  if (command === "serve") return { buildId: "dev", commit };
  const stamp = Math.floor(Date.now() / 1000);
  return { buildId: `${commit}-${stamp}`, commit };
}

function versionManifestPlugin(buildId: string, commit: string): Plugin {
  return {
    name: "riftboard-version-manifest",
    generateBundle() {
      this.emitFile({
        type: "asset",
        fileName: "version.json",
        source: `${JSON.stringify({ buildId, commit })}\n`,
      });
    },
  };
}

export default defineConfig(({ command }) => {
  const { buildId, commit } = resolveBuildMeta(command);
  return {
    // GitHub Pages serves a project site under /<repo>/. The deploy workflow sets
    // PAGES_BASE=/riftboard/; local builds, dev, and the e2e harness stay at "/".
    base: (typeof process !== "undefined" && process.env.PAGES_BASE) || "/",
    define: {
      __RIFTBOARD_BUILD_ID__: JSON.stringify(buildId),
    },
    plugins: [solid(), versionManifestPlugin(buildId, commit)],
    server: {
      port: 5173,
      fs: { allow: [searchForWorkspaceRoot(process.cwd())] },
    },
    build: {
      outDir: "dist",
    },
  };
});
