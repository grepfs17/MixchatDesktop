import { spawn } from "node:child_process";
import path from "node:path";
import { fileURLToPath } from "node:url";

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
const mode = process.argv[2] || "local";
const args = ["dev"];
if (mode === "local") {
  // Local mode starts its own server on the dev URL, so waiting for an
  // external frontend dev server would deadlock before the app can launch.
  args.push("--no-dev-server-wait");
}

const child = spawn(process.execPath, [tauriCli, ...args], {
  cwd: projectRoot,
  stdio: "inherit",
  env: { ...process.env, MIXCHAT_MODE: mode },
});

child.on("exit", (code, signal) => {
  if (signal) {
    process.kill(process.pid, signal);
  } else {
    process.exit(code ?? 0);
  }
});
