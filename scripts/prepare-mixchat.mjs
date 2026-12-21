import { cp, readdir, readFile, writeFile, rm } from "node:fs/promises";
import { existsSync } from "node:fs";
import { pathToFileURL } from "node:url";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { runSecretCheck } from "./check-secrets.mjs";
import { parseEnvFile } from "./env.mjs";
import {
  containsYoutubeSentinels,
  patchYoutubeRuntimeCredentials,
} from "./runtime-credentials.mjs";

const projectRoot = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "..",
);
const mixchatRoot = process.env.MIXCHAT_DIR
  ? path.resolve(process.env.MIXCHAT_DIR)
  : path.resolve(projectRoot, "..", "Mixchat");
const srcDist = path.join(mixchatRoot, "dist");
const outRoot = path.join(projectRoot, "build", "mixchat");
const outDist = path.join(outRoot, "dist");

if (!existsSync(path.join(srcDist, "server", "entry.mjs"))) {
  console.error(
    `[prepare] No Mixchat build found at ${srcDist}. Run "bun --cwd ${mixchatRoot} run build" first.`,
  );
  process.exit(1);
}

// Astro's Node adapter bakes the build machine's absolute paths into the server
// bundle (client/server dirs, session storage base). Those break on another OS
// (e.g. file:///home/... is invalid on Windows). OpenSSL note: the client/server
// URLs are only used to compute a relative offset, so any valid absolute URL
// with the same client/ + server/ sibling layout works.
const rootUrl = pathToFileURL(mixchatRoot).href.replace(/\/?$/, "/");
const sessionBase = path.join(mixchatRoot, "node_modules", ".astro", "sessions");
// Must be a drive-absolute file URL for Windows `fileURLToPath` to accept it.
// The value is never read from disk — it only anchors the relative client/
// server offset — so a synthetic C:/ path is safe on every platform.
const PORTABLE_ROOT_URL = "file:///C:/mixchat/";
const PORTABLE_SESSION_BASE = "./mixchat-sessions";

console.log(`[prepare] source: ${srcDist}`);
console.log(`[prepare] output: ${outDist}`);

await rm(outRoot, { recursive: true, force: true });
await cp(srcDist, outDist, { recursive: true });

const entryPath = path.join(outDist, "server", "entry.mjs");
let entry = await readFile(entryPath, "utf8");

let urlReplacements = 0;
if (entry.includes(rootUrl)) {
  urlReplacements = entry.split(rootUrl).length - 1;
  entry = entry.split(rootUrl).join(PORTABLE_ROOT_URL);
}
let sessionReplacements = 0;
if (entry.includes(sessionBase)) {
  sessionReplacements = entry.split(sessionBase).length - 1;
  entry = entry.split(sessionBase).join(PORTABLE_SESSION_BASE);
}

// A compiled Bun executable runs from its virtual filesystem, so Astro's
// walk up from import.meta.url cannot find the on-disk client directory. Let
// the shell pass that directory explicitly through the environment.
const clientDirPattern =
  /function resolveClientDir\(options\) \{\r?\n(\s*)const rel = options\.client;/;
let clientDirReplacements = 0;
entry = entry.replace(clientDirPattern, (_match, indent) => {
  clientDirReplacements += 1;
  return (
    `function resolveClientDir(options) {\n` +
    `${indent}if (process.env.MIXCHAT_CLIENT_DIR) return process.env.MIXCHAT_CLIENT_DIR;\n` +
    `${indent}const rel = options.client;`
  );
});
if (clientDirReplacements === 0) {
  throw new Error(
    "[prepare] Could not patch Astro client directory resolution. The compiled sidecar requires the MIXCHAT_CLIENT_DIR hook.",
  );
}

await writeFile(entryPath, entry);

console.log(
  `[prepare] patched ${urlReplacements} build-root URL(s), ${sessionReplacements} session path(s), ` +
    `${clientDirReplacements} client directory guard(s).`,
);
if (urlReplacements === 0 && sessionReplacements === 0) {
  console.warn(
    "[prepare] WARNING: no baked absolute paths were found. The bundle may already be portable, or the expected build layout changed.",
  );
}

// The Mixchat build inlines `import.meta.env`. Replace the YouTube OAuth
// placeholders with runtime lookups so the shell can forward credentials saved
// by the user. Server code prefers `process.env`; client code keeps the value
// baked at build time because it cannot read the environment.
const desktopEnvFile = path.join(projectRoot, ".env.desktop");
const desktopEnv = existsSync(desktopEnvFile)
  ? parseEnvFile(desktopEnvFile)
  : {};
const fallbackClientId = desktopEnv.PUBLIC_YOUTUBE_CLIENT_ID || "";
const fallbackClientSecret = desktopEnv.YOUTUBE_CLIENT_SECRET || "";

let serverCredentialReplacements = 0;
let clientCredentialReplacements = 0;
let filesPatched = 0;
const patchableExtensions = new Set([".mjs", ".js", ".cjs", ".html", ".htm"]);

for await (const file of walkFiles(outDist)) {
  if (!patchableExtensions.has(path.extname(file).toLowerCase())) continue;

  let text;
  try {
    text = await readFile(file, "utf8");
  } catch {
    continue;
  }
  if (!containsYoutubeSentinels(text)) continue;

  const relative = path.relative(outDist, file).split(path.sep).join("/");
  const mode = relative.startsWith("server/") ? "server" : "client";
  const result = patchYoutubeRuntimeCredentials(text, {
    fallbackClientId,
    fallbackClientSecret,
    mode,
  });
  if (!result.replacements) {
    throw new Error(
      `[prepare] YouTube credential placeholder in ${relative} is not a standalone string literal`,
    );
  }

  await writeFile(file, result.text);
  filesPatched += 1;
  if (mode === "server") serverCredentialReplacements += result.replacements;
  else clientCredentialReplacements += result.replacements;
}

if (serverCredentialReplacements + clientCredentialReplacements === 0) {
  console.warn(
    "[prepare] WARNING: no YouTube credential placeholders found. User-provided OAuth clients will not take effect.",
  );
} else {
  console.log(
    `[prepare] wired runtime YouTube credentials in ${filesPatched} file(s) ` +
      `(${serverCredentialReplacements} server, ${clientCredentialReplacements} client).`,
  );
}

async function* walkFiles(dir) {
  let entries;
  try {
    entries = await readdir(dir, { withFileTypes: true });
  } catch {
    return;
  }
  for (const entry of entries) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) yield* walkFiles(full);
    else if (entry.isFile()) yield full;
  }
}

const { ok: secretsOk } = await runSecretCheck({
  distDir: outDist,
  mixchatRoot,
  projectRoot,
});
if (!secretsOk) process.exit(1);
