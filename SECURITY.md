# Security

This document describes what ships inside Mixchat Desktop binaries, why that is
acceptable, and how to reduce risk when distributing. It complements the OAuth
section of the [README](./README.md).

## Threat model

The desktop app is a locally run Tauri shell around the Mixchat Astro server.
The end user owns the machine and can read every file the app ships, including
the compiled Bun sidecar that embeds the server bundle. Therefore **any value
baked into the build must be assumed public**. Encryption or obfuscation only
delays extraction.

The app also bundles a Bun runtime inside that executable. Treat it like any
other executable in the installer, AppImage, or DMG. The server binds to
`127.0.0.1` by default and the webview loads a loopback origin.

## What is embedded

The build profile is chosen by whether `.env.desktop` exists at build time (see
`scripts/build-mixchat.mjs`).

| Value | Embedded? | Notes |
|---|---|---|
| Public Twitch client ID | Yes | Public identifier, not a secret |
| Twitch client secret | **No** | Desktop uses the Device Code Grant (public client) |
| Public Google/YouTube client ID | Yes | Public identifier |
| Google **Desktop-app** client secret | Yes | Non-confidential by Google's classification |
| User-supplied YouTube client ID and secret | **No, only at runtime** | Stored in the app data folder and passed to the sidecar through its environment |
| User-supplied TikTok API key and session ID | **No, only at runtime** | Stored in the app data folder and passed to the sidecar through its environment |
| Hosted-site Google web client ID | No | Overridden by `.env.desktop` |
| Hosted-site Google web client secret | **No** | Build guard fails if present |
| `YT_PROXY` / `YT_PROXY_TOKEN` | **No** | Never set by the desktop profile |
| Twitch GQL client ID | Yes | Public (Twitch's own web client id) |

## Why the Google desktop client secret is not a problem

Google documents that the client secret for **Desktop app** OAuth clients is
**not treated as a secret**. It is routinely embedded in installed apps such as
gcloud, rclone and the GitHub CLI. A leaked secret alone is useless because:

- Exchanging the secret for tokens still requires an authorization `code` bound
  to the registered redirect URI (`http://localhost:3000/...`), which can only
  be produced by a user completing the consent flow.
- The desktop flow uses **PKCE**. The `code_verifier` is generated per login and
  kept only in a short-lived pending handoff record. Without the matching
  verifier the code cannot be redeemed.

An attacker who extracts the secret cannot access any user's Twitch or YouTube
account.

### Residual risks

The realistic risks of exposing the desktop client ID and secret are:

- **Brand and consent impersonation**: someone can build an app that reuses your
  client ID so Google's consent screen shows Mixchat and your OAuth branding.
- **Quota and abuse**: your Google Cloud project's OAuth quota can be consumed,
  and abusive traffic can get the OAuth client or project suspended by Google.

## Recommended: isolate the desktop OAuth client

1. Use a dedicated Google Cloud project for the desktop Desktop-app OAuth
   client, separate from the website's project.
2. Configure the OAuth consent screen with the correct app name, logo and
   support links.
3. Set quotas and budgets, and enable budget and abuse alerts.
4. Monitor token issuance and error rates in Google Cloud logs.
5. Rotate the client secret if a release binary is suspected to have been
   abused. Ship an updated build, since existing installs keep the old value.

For Twitch, use a **Public** client so there is no secret to leak.

## Runtime YouTube credentials

The menu's **YouTube OAuth credentials** item lets a user replace the baked
Google OAuth client. The shell validates the pair, writes
`youtube-credentials.json` under the app data folder, and restarts the local
server with `PUBLIC_YOUTUBE_CLIENT_ID` and `YOUTUBE_CLIENT_SECRET` in its
environment. On Unix the file is created with mode `0600`. On Windows it
inherits the user profile's ACLs.

The Mixchat build inlines `import.meta.env`, so `scripts/build-mixchat.mjs`
bakes placeholders and `scripts/prepare-mixchat.mjs` rewrites server code to
prefer `process.env` over the baked fallback. Client code keeps only the public
client ID and never receives the secret. The secret guard still runs on the
patched bundle and only allows the secret declared in `.env.desktop`.

A user-supplied client uses that user's Google Cloud project and quota. It does
not change the loopback redirect URI. Google's **Desktop app** client type
accepts loopback redirects without a redirect URI field, so a desktop client
needs no extra registration. A **Web application** client would need
`http://localhost:<port>/auth/youtube/callback` registered for the same port.

## Runtime TikTok credentials

The menu's **TikTok credentials** item lets a user enable TikTok message
sending with their own Euler Stream API key and TikTok session cookie. The
shell validates the API key, `sessionid` value, optional target IDC (default
`useast1a`), and owner Twitch login, then writes `tiktok-credentials.json` in
the app data folder with mode `0600` on Unix. The values are forwarded only to
the spawned sidecar as `TIKTOK_API_KEY`, `TIKTOK_SESSION_ID`,
`TIKTOK_TT_TARGET_IDC`, and `TIKTOK_OWNER_TWITCH`, never baked into the bundle
or returned by the status command. Removing the credentials deletes the file
and clears the runtime overrides. Sidecar logs redact `sessionid` and API key
values.

## Auth handoff

Google sign-in runs in the system browser, so the app window cannot receive the
session through `window.opener`. The server keeps a pending handoff record with
these properties:

- random 48-character state and handoff IDs
- PKCE verifier generated per login
- 10 minute TTL
- at most 20 pending records
- single use, consumed by the first successful poll
- results are only returned to the app that holds the matching handoff ID

The poll response sets the httpOnly auth cookies in the app's own cookie jar.
The system browser never receives them.

## Build guard

`scripts/check-secrets.mjs` fails the build if any confidential value reaches
the bundle. It runs at the end of `bun run server:build` and
`bun run tauri:prepare`, and can be run standalone:

```bash
bun run check:secrets
```

It scans the compiled output for:

- the hosted site's sensitive values (`*_SECRET`, `*_TOKEN`, `*_COOKIE`,
  `*_POTOKEN`, `*_API_KEY`, `TIKTOK_SESSION_ID` from the environment and
  `../Mixchat/.env`) that are not also provided by `.env.desktop`; and
- any Google client secret (`GOCSPX-...`) that is not the one from
  `.env.desktop`.

This also makes the forgot-`.env.desktop` footgun safe. Such a build bakes the
web secrets and the guard refuses to proceed.

## Runtime boundaries

- Workspace windows load `http://localhost:<port>`. The capability lists only
  the workspace windows (`main` and `window-*`) and grants no core or plugin
  permissions. The gate on the app's own commands (menu, downloads, tabs) is
  the page origin rather than that window list: with no command permissions
  defined, Tauri allows a local origin outright and rejects any non-local one.
  The local origins are the Mixchat server and the tab strip, so remote pages
  never reach the commands.
- Twitch and about child windows are outside that capability and run remote
  origins, so their pages are rejected before app commands are dispatched.
- The Google credentials help window loads a static `file://` page with no
  scripts. Its links are handed to the system browser.
- Navigation away from localhost is normally cancelled and opened in the
  system browser. Development builds make one exception: after a Twitch OAuth
  authorize URL starts the sign-in flow, pages on `id.twitch.tv` and
  `passport.twitch.tv`, plus Twitch's login, signup, and verify paths, stay in
  the tab webview for up to ten minutes so the `oauth_state` cookie survives. The injected shell scripts (shortcuts, menu,
  downloads, dialogs) return early unless the page origin is the local Mixchat
  server, and remote origins still have no command permissions. App-origin
  `window.open` targets open in a new tab, external ones in the system browser.
- The server sidecar is started by Rust. The sidecar name and arguments are fixed
  at build time.
- The shell holds every loopback address the window hostname resolves to that
  the sidecar did not bind, and forwards those connections to the sidecar. An
  IPv6-only listener on `localhost` cannot answer the window origin.
- `POST /api/desktop/open` only exists in desktop builds, accepts only `http(s)`
  URLs, and spawns the system browser. It never navigates the webview.
- The Bun child runs in its own process group or job object so it is killed with
  the app.
- Portable builds keep `mixchat-bun`, the client assets, and all app data next
  to the executable. Extract the zip to a folder the user controls. Do not place
  it in a shared or world-writable location, since anyone who can write there
  could replace the sidecar.

## Updates and code signing

Installed Windows NSIS builds, Linux AppImages, and macOS builds use Tauri's
updater plugin.
The shell checks
`https://github.com/grepfs17/MixchatDesktop/releases/latest/download/latest.json`
over HTTPS and installs only artifacts whose minisign signature matches the
public key baked into `src-tauri/tauri.conf.json`. The private key lives only
in the `TAURI_SIGNING_PRIVATE_KEY` CI secret. An attacker who can replace the
manifest or the download cannot install code without that key.

The portable Windows zip uses the same signed manifest entry
(`windows-x86_64-portable`). After the signed zip is downloaded, the app exits
and a bundled PowerShell helper waits for the process to finish, extracts the
zip, replaces the program files, preserves `app-data`, and restarts the app.
The helper script is embedded in the Rust binary and paths are passed as
arguments. The zip is verified before it reaches the helper.

The NSIS installer, AppImage, and macOS DMG are still not Authenticode,
Developer ID signed, or notarized, so Windows SmartScreen, Linux desktops, and
Gatekeeper may warn or block the first manual install. The macOS app is ad-hoc
signed, so Gatekeeper shows its unidentified-developer prompt instead of
reporting the app as damaged. The user opens it once via right-click, Open, and
confirms in System Settings. Updater artifacts are signed separately, and the
updater verifies that signature before running the installer, replacing the
AppImage, or replacing the app bundle. The updater runs from Rust, so it does
not add any Tauri IPC permission to the webview.

If the update signing key is lost, existing installs cannot verify new
artifacts. Rotating the public key in the app requires shipping the new key
through a release signed with the old key. Back up the private key and its
password outside the repository.
