import { spawnSync } from "node:child_process";

/**
 * Spawn Bun synchronously with stdio inherited. Returns the spawnSync result
 * (callers check `status`). A failed start is reported on stderr and surfaces
 * as `status === null`.
 */
export function runBun(args, options = {}) {
  const result = spawnSync("bun", args, {
    cwd: options.cwd,
    env: options.env ?? process.env,
    stdio: "inherit",
  });
  if (result.error) {
    console.error(`[bun] failed to start: ${result.error.message}`);
  }
  return result;
}
