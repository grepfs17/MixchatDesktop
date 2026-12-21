import { spawnSync } from "node:child_process";
import { existsSync } from "node:fs";
import { chmod, mkdir, rm } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { runBun } from "./bun.mjs";
import {
  bunPlatform,
  bunVersion,
  ensureBunRuntime,
  hostTriple,
} from "./fetch-bun.mjs";

const projectRoot = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "..",
);
const buildRoot = path.join(projectRoot, "build", "mixchat");
const entry = path.join(buildRoot, "dist", "server", "entry.mjs");
const xhrWorkerEntry = path.join(
  buildRoot,
  "node_modules",
  "jsdom",
  "lib",
  "jsdom",
  "living",
  "xhr",
  "xhr-sync-worker.js",
);
const binariesDir = path.join(projectRoot, "src-tauri", "binaries");
const force = process.argv.includes("--force") || process.env.MIXCHAT_FORCE_BUN === "1";

function compileTarget(platform) {
  switch (platform) {
    case "windows-x64":
      return "bun-windows-x64";
    case "windows-aarch64":
      return "bun-windows-arm64";
    case "linux-x64":
      return "bun-linux-x64";
    case "linux-aarch64":
      return "bun-linux-arm64";
    case "darwin-x64":
      return "bun-darwin-x64";
    case "darwin-aarch64":
      return "bun-darwin-arm64";
    default:
      throw new Error(`Unsupported Bun compile target: ${platform}`);
  }
}

if (!existsSync(entry)) {
  console.error(
    `[sidecar] No prepared Mixchat server entry at ${entry}. Run "bun run prepare:server" first.`,
  );
  process.exit(1);
}
if (!existsSync(xhrWorkerEntry)) {
  console.error(
    `[sidecar] Missing jsdom sync XHR worker entrypoint at ${xhrWorkerEntry}. Run "bun run prepare:server" first.`,
  );
  process.exit(1);
}

const triple = hostTriple();
const platform = bunPlatform(triple);
const extension = platform.startsWith("windows") ? ".exe" : "";
const target = compileTarget(platform);
const destination = path.join(binariesDir, `mixchat-bun-${triple}${extension}`);

if (platform.startsWith("darwin") && process.platform !== "darwin") {
  throw new Error(
    "[sidecar] macOS sidecar builds must run on macOS so the binary can be ad-hoc signed",
  );
}

const runtime = await ensureBunRuntime(triple, { force });
await mkdir(binariesDir, { recursive: true });
await rm(destination, { force: true });

const result = runBun(
  [
    "build",
    "--compile",
    "--trim",
    `--target=${target}`,
    `--compile-executable-path=${runtime}`,
    "--outfile",
    destination,
    entry,
    xhrWorkerEntry,
  ],
  { cwd: buildRoot },
);
if ((result.status ?? 1) !== 0) {
  console.error("[sidecar] failed to compile the Mixchat server sidecar");
  process.exit(result.status ?? 1);
}

if (!platform.startsWith("windows")) {
  await chmod(destination, 0o755);
}

if (platform.startsWith("darwin")) {
  const sign = spawnSync("codesign", ["--force", "--sign", "-", destination], {
    stdio: "inherit",
  });
  if (sign.error) {
    console.error(`[sidecar] failed to start codesign: ${sign.error.message}`);
    process.exit(1);
  }
  if ((sign.status ?? 1) !== 0) {
    console.error("[sidecar] failed to ad-hoc sign the macOS sidecar");
    process.exit(sign.status ?? 1);
  }
}

console.log(
  `[sidecar] ${destination} (Bun ${bunVersion} runtime, --trim, target ${target})`,
);
