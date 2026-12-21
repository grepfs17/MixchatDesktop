import { existsSync } from "node:fs";
import { cp, mkdir, readFile, rename, rm, writeFile } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { parseEnvFile } from "./env.mjs";
import { runSecretCheck } from "./check-secrets.mjs";
import { runBun } from "./bun.mjs";

async function replaceFile(file, content) {
  const temporary = `${file}.mixchat-tmp`;
  await writeFile(temporary, content, "utf8");
  await rename(temporary, file);
}

const projectRoot = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "..",
);
const mixchatRoot = process.env.MIXCHAT_DIR
  ? path.resolve(process.env.MIXCHAT_DIR)
  : path.resolve(projectRoot, "..", "Mixchat");
const source = path.join(projectRoot, "build", "mixchat");
const destination = path.join(projectRoot, "src-tauri", "resources", "mixchat");
const desktopEnvFile = path.join(projectRoot, ".env.desktop");
const desktopEnv = existsSync(desktopEnvFile)
  ? parseEnvFile(desktopEnvFile)
  : {};

if (!desktopEnv.PUBLIC_TWITCH_CLIENT_ID) {
  console.warn(
    "[tauri-prepare] PUBLIC_TWITCH_CLIENT_ID is empty. Twitch sign-in will fail.",
  );
}
if (!desktopEnv.PUBLIC_YOUTUBE_CLIENT_ID) {
  console.warn(
    "[tauri-prepare] PUBLIC_YOUTUBE_CLIENT_ID is empty. YouTube sign-in will fail.",
  );
}

if (!existsSync(path.join(source, "dist", "server", "entry.mjs"))) {
  console.error(
    `[tauri-prepare] No prepared Mixchat bundle at ${source}. Run "bun run prepare:server" first.`,
  );
  process.exit(1);
}
if (!existsSync(path.join(source, "dist", "client"))) {
  console.error(
    `[tauri-prepare] No Mixchat client assets at ${path.join(source, "dist", "client")}.`,
  );
  process.exit(1);
}

await mkdir(destination, { recursive: true });
await rm(path.join(destination, "dist"), { recursive: true, force: true });
await rm(path.join(destination, "node_modules"), { recursive: true, force: true });
await rm(path.join(destination, "package.json"), { force: true });
await rm(path.join(destination, "bun.lock"), { force: true });
await rm(path.join(destination, "pnpm-lock.yaml"), { force: true });
await cp(
  path.join(source, "dist", "client"),
  path.join(destination, "dist", "client"),
  { recursive: true },
);
console.log(
  `[tauri-prepare] copied ${path.join(source, "dist", "client")} -> ${path.join(destination, "dist", "client")}`,
);

await ensureJsdom();
await patchCssTreeForCompile();
await patchJsdomForCompile();

// Re-scan the *shipped* copy: the guard earlier runs on build/mixchat/dist,
// but the client assets that land in the binary resources are copied here.
{
  const { ok } = await runSecretCheck({
    distDir: path.join(source, "dist"),
    mixchatRoot,
    projectRoot,
  });
  if (!ok) process.exit(1);
}
{
  const { ok } = await runSecretCheck({
    distDir: path.join(destination, "dist"),
    mixchatRoot,
    projectRoot,
  });
  if (!ok) process.exit(1);
}

/**
 * jsdom is kept external to the Vite server bundle because it reads a
 * stylesheet relative to __dirname, which does not survive ESM bundling. It is
 * installed here so Bun resolves it while compiling the sidecar, which embeds
 * it into the executable. The install is pinned by a vendored lockfile
 * (scripts/jsdom-lock) so the shipped transitive closure is reproducible;
 * `--frozen-lockfile` refuses to resolve fresh versions at build time.
 */
async function ensureJsdom() {
  const sourcePackage = path.join(
    mixchatRoot,
    "node_modules",
    "jsdom",
    "package.json",
  );
  if (!existsSync(sourcePackage)) {
    throw new Error(
      `[tauri-prepare] jsdom is not installed in ${mixchatRoot}. Run "bun install" there first.`,
    );
  }
  const version = JSON.parse(await readFile(sourcePackage, "utf8")).version;

  const installedPackage = path.join(
    source,
    "node_modules",
    "jsdom",
    "package.json",
  );
  if (existsSync(installedPackage)) {
    const installed = JSON.parse(await readFile(installedPackage, "utf8"))
      .version;
    if (installed === version) {
      console.log(`[tauri-prepare] jsdom ${version} already present`);
      return;
    }
  }

  const lockDir = path.join(projectRoot, "scripts", "jsdom-lock");
  const lockPackage = path.join(lockDir, "package.json");
  const lockFile = path.join(lockDir, "bun.lock");
  if (!existsSync(lockPackage) || !existsSync(lockFile)) {
    throw new Error(
      `[tauri-prepare] missing vendored jsdom lockfile in ${lockDir}. ` +
        `Regenerate with: cd scripts/jsdom-lock && bun install --ignore-scripts`,
    );
  }
  const lockedVersion = JSON.parse(await readFile(lockPackage, "utf8"))
    .dependencies?.jsdom;
  if (lockedVersion !== version) {
    throw new Error(
      `[tauri-prepare] Mixchat uses jsdom ${version} but scripts/jsdom-lock pins ${lockedVersion}. ` +
        `Update the lockfile: cd scripts/jsdom-lock && ` +
        `printf '{"private":true,"dependencies":{"jsdom":"%s"}}\\n' '${version}' > package.json && ` +
        `rm -f bun.lock && bun install --ignore-scripts`,
    );
  }

  await writeFile(
    path.join(source, "package.json"),
    `${JSON.stringify(
      { private: true, dependencies: { jsdom: version } },
      null,
      2,
    )}\n`,
    "utf8",
  );
  await cp(lockFile, path.join(source, "bun.lock"));

  const result = runBun(
    [
      "install",
      "--production",
      "--ignore-scripts",
      "--linker=hoisted",
      "--frozen-lockfile",
    ],
    { cwd: source },
  );
  if ((result.status ?? 1) !== 0) {
    throw new Error(
      "[tauri-prepare] failed to install jsdom for the server sidecar build",
    );
  }
  console.log(`[tauri-prepare] installed jsdom ${version} (frozen lockfile)`);
}

/**
 * css-tree loads its JSON data through createRequire(import.meta.url). Inside
 * a compiled Bun executable that resolves against the virtual `/$bunfs` root
 * instead of the on-disk node_modules tree, so the CSS data file is not found
 * at run time. Rewrite those three data modules to plain ESM imports before
 * bundling the sidecar.
 */
async function patchCssTreeForCompile() {
  const libDir = path.join(source, "node_modules", "css-tree", "lib");
  const dataPatchPath = path.join(libDir, "data-patch.js");
  const versionPath = path.join(libDir, "version.js");
  const dataPath = path.join(libDir, "data.js");
  if (!existsSync(dataPatchPath) || !existsSync(versionPath) || !existsSync(dataPath)) {
    throw new Error(
      "[tauri-prepare] css-tree data modules are missing from the jsdom install",
    );
  }

  let changed = false;

  const dataPatch = await readFile(dataPatchPath, "utf8");
  if (dataPatch.includes("createRequire")) {
    if (!dataPatch.includes("require('../data/patch.json')")) {
      throw new Error("[tauri-prepare] unexpected css-tree data-patch module");
    }
    await replaceFile(
      dataPatchPath,
      "import patch from '../data/patch.json';\n\nexport default patch;\n",
    );
    changed = true;
  }

  const version = await readFile(versionPath, "utf8");
  if (version.includes("createRequire")) {
    if (!version.includes("require('../package.json')")) {
      throw new Error("[tauri-prepare] unexpected css-tree version module");
    }
    await replaceFile(
      versionPath,
      "import pkg from '../package.json';\n\nexport const { version } = pkg;\n",
    );
    changed = true;
  }

  const data = await readFile(dataPath, "utf8");
  if (data.includes("createRequire")) {
    const original = [
      "import { createRequire } from 'module';",
      "import patch from './data-patch.js';",
      "",
      "const require = createRequire(import.meta.url);",
      "const mdnAtrules = require('mdn-data/css/at-rules.json');",
      "const mdnProperties = require('mdn-data/css/properties.json');",
      "const mdnSyntaxes = require('mdn-data/css/syntaxes.json');",
    ].join("\n");
    if (!data.includes(original)) {
      throw new Error("[tauri-prepare] unexpected css-tree data module");
    }
    const replacement = [
      "import patch from './data-patch.js';",
      "import mdnAtrules from 'mdn-data/css/at-rules.json';",
      "import mdnProperties from 'mdn-data/css/properties.json';",
      "import mdnSyntaxes from 'mdn-data/css/syntaxes.json';",
    ].join("\n");
    await replaceFile(dataPath, data.replace(original, replacement));
    changed = true;
  }

  if (changed) {
    console.log("[tauri-prepare] patched css-tree data modules for compilation");
  }
}

/**
 * jsdom reads its default stylesheet relative to __dirname at module load.
 * A compiled Bun executable runs from its virtual filesystem, so that path
 * points at the build machine and is not embedded. Inline the stylesheet into
 * the helper module before bundling the sidecar.
 */
async function patchJsdomForCompile() {
  const jsdomRoot = path.join(source, "node_modules", "jsdom", "lib", "jsdom");
  const computedStylePath = path.join(
    jsdomRoot,
    "living",
    "css",
    "helpers",
    "computed-style.js",
  );
  const stylesheetPath = path.join(jsdomRoot, "browser", "default-stylesheet.css");
  const xhrImplPath = path.join(
    jsdomRoot,
    "living",
    "xhr",
    "XMLHttpRequest-impl.js",
  );
  const xhrWorkerPath = path.join(
    jsdomRoot,
    "living",
    "xhr",
    "xhr-sync-worker.js",
  );
  if (
    !existsSync(computedStylePath) ||
    !existsSync(stylesheetPath) ||
    !existsSync(xhrImplPath) ||
    !existsSync(xhrWorkerPath)
  ) {
    throw new Error(
      "[tauri-prepare] jsdom stylesheet or sync worker modules are missing from the jsdom install",
    );
  }

  let changed = false;
  const original = await readFile(computedStylePath, "utf8");
  if (original.includes("fs.readFileSync")) {
    let patched = original.replace(
      /^const fs = require\("node:fs"\);\r?\nconst path = require\("node:path"\);\r?\n/m,
      "",
    );
    const loaderPattern =
      /const defaultStyleSheet = fs\.readFileSync\(\r?\n\s*path\.resolve\(__dirname, "\.\.\/\.\.\/\.\.\/browser\/default-stylesheet\.css"\),\r?\n\s*\{ encoding: "utf-8" \}\r?\n\);/;
    if (!loaderPattern.test(patched)) {
      throw new Error(
        "[tauri-prepare] unexpected jsdom default stylesheet loader",
      );
    }
    const stylesheet = await readFile(stylesheetPath, "utf8");
    patched = patched.replace(
      loaderPattern,
      `const defaultStyleSheet = ${JSON.stringify(stylesheet)};`,
    );
    await replaceFile(computedStylePath, patched);
    changed = true;
  } else if (!original.includes("const defaultStyleSheet = ")) {
    throw new Error("[tauri-prepare] unexpected jsdom computed-style module");
  }

  const xhrImpl = await readFile(xhrImplPath, "utf8");
  const workerUrl =
    'const syncWorkerFile = new URL("./node_modules/jsdom/lib/jsdom/living/xhr/xhr-sync-worker.js", import.meta.url);';
  const originalResolve =
    'const syncWorkerFile = require.resolve("./xhr-sync-worker.js");';
  const previousUrl =
    'const syncWorkerFile = new URL("./xhr-sync-worker.js", import.meta.url);';
  if (xhrImpl.includes(workerUrl)) {
    // Already patched.
  } else if (xhrImpl.includes(originalResolve)) {
    await replaceFile(xhrImplPath, xhrImpl.replace(originalResolve, workerUrl));
    changed = true;
  } else if (xhrImpl.includes(previousUrl)) {
    await replaceFile(xhrImplPath, xhrImpl.replace(previousUrl, workerUrl));
    changed = true;
  } else {
    throw new Error("[tauri-prepare] unexpected jsdom sync XHR worker module");
  }

  if (changed) {
    console.log("[tauri-prepare] patched jsdom modules for compilation");
  }
}
