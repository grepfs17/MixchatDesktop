import { spawnSync } from "node:child_process";
import { existsSync, readdirSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { runBun } from "./bun.mjs";

const projectRoot = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "..",
);
const tauriCli = path.join(
  projectRoot,
  "node_modules",
  "@tauri-apps",
  "cli",
  "tauri.js",
);

// `bun run tauri:prepare` runs once below; the inline config override nulls out
// beforeBuildCommand so `tauri build` does not rebuild the Mixchat bundle again.
const skipPrepare = JSON.stringify({ build: { beforeBuildCommand: null } });

// linuxdeploy's bundled strip cannot read .relr.dyn ELF sections emitted by
// modern toolchains, so AppImage bundling fails unless stripping is skipped.
process.env.NO_STRIP ??= "true";

// linuxdeploy's patchelf corrupts the Bun-compiled sidecar when it rewrites
// RPATHs, so route its calls through a wrapper that leaves the sidecar alone.
process.env.PATCHELF ??= path.join(
  projectRoot,
  "scripts",
  "linuxdeploy-patchelf.sh",
);

function run(command, args) {
  console.log(`[release-linux] $ ${path.basename(command)} ${args.join(" ")}`);
  const result = spawnSync(command, args, {
    cwd: projectRoot,
    stdio: "inherit",
  });
  if (result.error) {
    console.error(
      `[release-linux] failed to start: ${result.error.message}`,
    );
  }
  if ((result.status ?? 1) !== 0) process.exit(result.status ?? 1);
}

if (process.platform === "win32") {
  console.error(
    "[release-linux] This script builds the Linux AppImage. On Windows run: bun run release",
  );
  process.exit(1);
}

console.log("[release-linux] $ bun run tauri:prepare");
const prepare = runBun(["run", "tauri:prepare"], { cwd: projectRoot });
if ((prepare.status ?? 1) !== 0) process.exit(prepare.status ?? 1);

run(process.execPath, [
  tauriCli,
  "build",
  "--bundles",
  "appimage",
  "--config",
  skipPrepare,
]);

const appImageDir = path.join(
  projectRoot,
  "src-tauri",
  "target",
  "release",
  "bundle",
  "appimage",
);
const images = existsSync(appImageDir)
  ? readdirSync(appImageDir).filter((name) => name.endsWith(".AppImage"))
  : [];

if (images.length === 0) {
  console.error(
    "[release-linux] AppImage missing from target/release/bundle/appimage/",
  );
  process.exit(1);
}
const signature = `${images[0]}.sig`;
if (!existsSync(path.join(appImageDir, signature))) {
  console.error(
    "[release-linux] updater signature missing. Set TAURI_SIGNING_PRIVATE_KEY before building.",
  );
  process.exit(1);
}
console.log(
  `[release-linux] appimage: src-tauri/target/release/bundle/appimage/${images[0]}`,
);
console.log(
  `[release-linux] signature: src-tauri/target/release/bundle/appimage/${signature}`,
);
