import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { createWriteStream, existsSync } from "node:fs";
import { chmod, mkdir, readFile, readdir, rm } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const projectRoot = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "..",
);
const cacheDir = path.join(projectRoot, "src-tauri", ".cache", "bun");
export const bunVersion = (process.env.BUN_VERSION || "1.5.0").replace(/^v/, "");

export function hostTriple() {
  if (process.env.TAURI_ENV_TARGET_TRIPLE) return process.env.TAURI_ENV_TARGET_TRIPLE;
  if (process.env.TARGET) return process.env.TARGET;
  try {
    return execFileSync("rustc", ["--print", "host-tuple"], {
      encoding: "utf8",
    }).trim();
  } catch {
    const info = execFileSync("rustc", ["-vV"], { encoding: "utf8" });
    const match = info.match(/^host: (\S+)$/m);
    if (!match) throw new Error("Unable to determine the Rust host target triple");
    return match[1];
  }
}

export function bunPlatform(triple) {
  if (triple.startsWith("x86_64-pc-windows")) return "windows-x64";
  if (triple.startsWith("aarch64-pc-windows")) return "windows-aarch64";
  if (triple.startsWith("x86_64-unknown-linux")) return "linux-x64";
  if (triple.startsWith("aarch64-unknown-linux")) return "linux-aarch64";
  if (triple.startsWith("x86_64-apple-darwin")) return "darwin-x64";
  if (triple.startsWith("aarch64-apple-darwin")) return "darwin-aarch64";
  throw new Error(`Unsupported target triple for the Bun sidecar: ${triple}`);
}

async function download(url, destination) {
  const response = await fetch(url);
  if (!response.ok) {
    throw new Error(`Failed to download ${url}: HTTP ${response.status}`);
  }
  await mkdir(path.dirname(destination), { recursive: true });
  const file = createWriteStream(destination);
  const body = response.body;
  if (!body) throw new Error(`Empty response for ${url}`);
  for await (const chunk of body) {
    if (!file.write(chunk)) {
      await new Promise((resolve) => file.once("drain", resolve));
    }
  }
  await new Promise((resolve, reject) => {
    file.end((error) => (error ? reject(error) : resolve()));
  });
}

async function sha256(file) {
  const data = await readFile(file);
  return createHash("sha256").update(data).digest("hex");
}

async function extract(archive, destination) {
  await rm(destination, { recursive: true, force: true });
  await mkdir(destination, { recursive: true });
  try {
    execFileSync("tar", ["-xf", archive, "-C", destination], { stdio: "ignore" });
  } catch {
    execFileSync("unzip", ["-o", archive, "-d", destination], { stdio: "ignore" });
  }
}

async function findBun(root, extension) {
  const entries = await readdir(root, { withFileTypes: true });
  for (const entry of entries) {
    const full = path.join(root, entry.name);
    if (entry.isDirectory()) {
      const nested = await findBun(full, extension);
      if (nested) return nested;
    } else if (entry.name === `bun${extension}`) {
      return full;
    }
  }
  return null;
}

/**
 * Download and extract the pinned Bun runtime for a target triple, returning
 * the path to the vanilla runtime executable inside the cache. The runtime is
 * used as the base image for `bun build --compile --trim`.
 */
export async function ensureBunRuntime(triple, { force = false } = {}) {
  const platform = bunPlatform(triple);
  const extension = platform.startsWith("windows") ? ".exe" : "";
  const archiveName = `bun-${platform}.zip`;
  const archive = path.join(cacheDir, `bun-${bunVersion}-${platform}.zip`);
  const shasumsFile = path.join(cacheDir, `SHASUMS256-${bunVersion}.txt`);
  const extracted = path.join(cacheDir, `bun-${bunVersion}-${platform}`);
  const base = `https://github.com/oven-sh/bun/releases/download/bun-v${bunVersion}`;

  if (force) {
    await rm(archive, { force: true });
    await rm(shasumsFile, { force: true });
    await rm(extracted, { recursive: true, force: true });
  }

  await mkdir(cacheDir, { recursive: true });

  if (!existsSync(archive)) {
    console.log(`[fetch-bun] downloading ${base}/${archiveName}`);
    await download(`${base}/${archiveName}`, archive);
  }
  if (!existsSync(shasumsFile)) {
    await download(`${base}/SHASUMS256.txt`, shasumsFile);
  }

  const shasums = await readFile(shasumsFile, "utf8");
  const expected = shasums
    .split(/\r?\n/)
    .map((line) => line.trim().split(/\s+/))
    .find((parts) => parts[1] === archiveName)?.[0];
  if (!expected) {
    throw new Error(`No checksum found for ${archiveName}`);
  }
  const actual = await sha256(archive);
  if (actual !== expected) {
    throw new Error(`Checksum mismatch for ${archiveName}: ${actual} != ${expected}`);
  }

  let source = existsSync(extracted) ? await findBun(extracted, extension) : null;
  if (!source) {
    console.log(`[fetch-bun] extracting ${archiveName}`);
    await extract(archive, extracted);
    source = await findBun(extracted, extension);
  }
  if (!source) {
    throw new Error(`Bun binary not found in ${extracted}`);
  }
  if (!platform.startsWith("windows")) {
    await chmod(source, 0o755);
  }
  return source;
}

async function main() {
  const force = process.argv.includes("--force") || process.env.MIXCHAT_FORCE_BUN === "1";
  const triple = hostTriple();
  const source = await ensureBunRuntime(triple, { force });
  console.log(`[fetch-bun] runtime for ${triple}: ${source} (${bunVersion})`);
}

if (
  process.argv[1] &&
  import.meta.url === pathToFileURL(process.argv[1]).href
) {
  await main();
}
