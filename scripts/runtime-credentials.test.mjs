import test from "node:test";
import assert from "node:assert/strict";

import {
  YOUTUBE_CLIENT_ID_SENTINEL,
  YOUTUBE_CLIENT_SECRET_SENTINEL,
  containsYoutubeSentinels,
  patchYoutubeRuntimeCredentials,
} from "./runtime-credentials.mjs";

const clientId = "123-example.apps.googleusercontent.com";
const clientSecret = "GOCSPX-exampleSecret";

test("server code reads credentials from the environment first", () => {
  const source = `const env = {
  "PUBLIC_YOUTUBE_CLIENT_ID": "${YOUTUBE_CLIENT_ID_SENTINEL}",
  "YOUTUBE_CLIENT_SECRET": "${YOUTUBE_CLIENT_SECRET_SENTINEL}"
};`;

  const { text, replacements } = patchYoutubeRuntimeCredentials(source, {
    fallbackClientId: clientId,
    fallbackClientSecret: clientSecret,
    mode: "server",
  });

  assert.equal(replacements, 2);
  assert.ok(
    text.includes(
      `(process.env.PUBLIC_YOUTUBE_CLIENT_ID||"${clientId}")`,
    ),
  );
  assert.ok(
    text.includes(
      `(process.env.YOUTUBE_CLIENT_SECRET||"${clientSecret}")`,
    ),
  );
  assert.equal(containsYoutubeSentinels(text), false);
});

test("client code gets the literal client id and no secret", () => {
  const source = `const id = "${YOUTUBE_CLIENT_ID_SENTINEL}";const secret = "${YOUTUBE_CLIENT_SECRET_SENTINEL}";`;

  const { text, replacements } = patchYoutubeRuntimeCredentials(source, {
    fallbackClientId: clientId,
    fallbackClientSecret: clientSecret,
    mode: "client",
  });

  assert.equal(replacements, 2);
  assert.ok(text.includes(`const id = "${clientId}";`));
  assert.ok(text.includes('const secret = "";'));
  assert.equal(text.includes(clientSecret), false);
});

test("fallback values are escaped as JavaScript strings", () => {
  const source = `const id = "${YOUTUBE_CLIENT_ID_SENTINEL}";`;

  const { text } = patchYoutubeRuntimeCredentials(source, {
    fallbackClientId: 'quote" newline\n',
    mode: "server",
  });

  assert.ok(text.includes('process.env.PUBLIC_YOUTUBE_CLIENT_ID||"quote\\" newline\\n"'));
  assert.equal(text.includes("PUBLIC_YOUTUBE_CLIENT_ID :"), false);
});

test("files without sentinels are left alone", () => {
  const source = "const id = 'already-baked';";
  const { text, replacements } = patchYoutubeRuntimeCredentials(source, {
    fallbackClientId: clientId,
    mode: "server",
  });

  assert.equal(replacements, 0);
  assert.equal(text, source);
  assert.equal(containsYoutubeSentinels(text), false);
});
