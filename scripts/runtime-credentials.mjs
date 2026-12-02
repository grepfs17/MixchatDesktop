/**
 * Build-time placeholders for the Google/YouTube OAuth client. The Mixchat
 * build inlines its `import.meta.env` values, so the shell bakes sentinels and
 * this module rewrites them into runtime lookups. That lets a user replace the
 * bundled client ID and secret without rebuilding the app.
 */
export const YOUTUBE_CLIENT_ID_SENTINEL = "__MIXCHAT_YOUTUBE_CLIENT_ID__";
export const YOUTUBE_CLIENT_SECRET_SENTINEL = "__MIXCHAT_YOUTUBE_CLIENT_SECRET__";

function quotedVariants(value) {
  return [`"${value}"`, `'${value}'`, `\`${value}\``];
}

/**
 * Replace the sentinels in one bundle file.
 *
 * Server files prefer `process.env`, falling back to the value baked at build
 * time. Client files cannot read `process.env`, so they receive the fallback
 * literal. A secret must never be shipped to the browser, so client code gets
 * an empty secret.
 *
 * @param {string} text
 * @param {{
 *   fallbackClientId: string,
 *   fallbackClientSecret: string,
 *   mode: "server" | "client",
 * }} options
 * @returns {{ text: string, replacements: number }}
 */
export function patchYoutubeRuntimeCredentials(
  text,
  { fallbackClientId = "", fallbackClientSecret = "", mode },
) {
  let output = text;
  let replacements = 0;

  const replace = (sentinel, replacement) => {
    for (const literal of quotedVariants(sentinel)) {
      const count = output.split(literal).length - 1;
      if (!count) continue;
      replacements += count;
      output = output.split(literal).join(replacement);
    }
  };

  if (mode === "server") {
    replace(
      YOUTUBE_CLIENT_ID_SENTINEL,
      `(process.env.PUBLIC_YOUTUBE_CLIENT_ID||${JSON.stringify(fallbackClientId)})`,
    );
    replace(
      YOUTUBE_CLIENT_SECRET_SENTINEL,
      `(process.env.YOUTUBE_CLIENT_SECRET||${JSON.stringify(fallbackClientSecret)})`,
    );
  } else {
    replace(
      YOUTUBE_CLIENT_ID_SENTINEL,
      JSON.stringify(String(fallbackClientId ?? "")),
    );
    replace(YOUTUBE_CLIENT_SECRET_SENTINEL, '""');
  }

  return { text: output, replacements };
}

export function containsYoutubeSentinels(text) {
  return (
    text.includes(YOUTUBE_CLIENT_ID_SENTINEL) ||
    text.includes(YOUTUBE_CLIENT_SECRET_SENTINEL)
  );
}
