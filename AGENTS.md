# MixchatDesktop: AI Agent Guide

## Overview

**MixchatDesktop** is a Tauri 2 desktop shell for Mixchat. A Rust shell (`src-tauri/`) spawns the Mixchat Astro server on a bundled compiled Bun sidecar (`mixchat-bun`), waits for it to answer on `http://localhost:3000`, and opens the UI in system webviews (WebView2 on Windows, WebKitGTK on Linux, WKWebView on macOS). Each native window hosts a tab strip and one webview per stream tab. The Mixchat source is consumed from the sibling checkout `../Mixchat` (https://github.com/grepfs17/Mixchat) and is not forked here. Distribution: Windows NSIS installer and portable zip, Linux AppImage, macOS arm64 DMG.
- Build, run, and configuration details in README.md
- Threat model and what ships inside binaries in SECURITY.md

## Operating principles
- Working code only. Plausibility is not correctness. Verify before reporting done.
- Never fabricate file paths, APIs, commit hashes, command output, or test results. Read the file, run the command, or say what is unknown.
- Say when a premise appears wrong before implementing around it.
- Ask before proceeding only when a request has multiple plausible interpretations and the choice materially affects the result.
- Touch only what the task requires. Avoid drive-by refactors, formatting, or cleanup.
- Keep communication direct and concise. Skip flattery, filler, ceremonial openings, and emoji.
- Avoid em dashes (U+2014) and semicolons in comments, prose, and user-facing text. Use commas, colons, periods, or parentheses instead.
- Add comments only when necessary. Keep them concise and easy to read, and explain non-obvious intent instead of restating the code.

## Command execution
- Use always bun, avoid npm commands. In case of using npx use bunx or bun x instead.
- Prefer running code, tests, and checks over guessing.
- Read complete errors, logs, and stack traces before fixing them.
- For Rust changes run `cargo check` and `cargo test` inside `src-tauri/` before reporting done.
- The secret guard (`scripts/check-secrets.mjs`) runs in every packaging path and must pass. It never prints secret values, keep it that way.
- Spawn Bun synchronously through `scripts/bun.mjs` so failed starts are reported consistently. Bun is a native executable, so no `cmd.exe` wrapper is needed on Windows.
- Update README.md when scripts, commands, or the architecture described there change.

## Environment Variables

Shell runtime keys (read by `src-tauri/src/config.rs`, forwarded to the sidecar only if allowlisted):

| Variable | Purpose |
|----------|---------|
| `MIXCHAT_PORT` | Local server port (default `3000`, must match OAuth redirects) |
| `MIXCHAT_HOST` | Server listen address (default `127.0.0.1`, forced loopback when packaged) |
| `MIXCHAT_URL` | Origin the window loads (default `http://localhost:<port>`) |
| `MIXCHAT_DIR` | Mixchat checkout if not `../Mixchat` |
| `MIXCHAT_CONFIG` | Explicit desktop `.env` file |
| `MIXCHAT_MODE` | `dev`, `local`, or `packaged` (normally inferred) |

Build-time keys (`.env.desktop`, see `.env.desktop.example`, baked into the Mixchat bundle by `bun run server:build`):

| Variable | Purpose |
|----------|---------|
| `PUBLIC_APP_PLATFORM` | Set to `desktop` by the build when `.env.desktop` exists |
| `PUBLIC_TWITCH_CLIENT_ID` | Public Twitch app client ID (Device Code Grant) |
| `PUBLIC_YOUTUBE_CLIENT_ID` | Google OAuth client ID (type Desktop app) |
| `YOUTUBE_CLIENT_SECRET` | Google Desktop-app client secret (non-confidential, baked) |
| `PUBLIC_TWITCH_ONLY` | Set to `true` to disable all Google/YouTube integrations |

The YouTube pair is only a default. Users can override both at runtime from the
app menu (YouTube OAuth credentials). The shell writes
`youtube-credentials.json` to the app data folder and forwards the values to the
sidecar, which prefers `process.env` over the baked values.

## Commands

| Command | Purpose |
|---------|---------|
| `bun run dev` | Tauri dev mode against an external Mixchat dev server |
| `bun run start` | Run the shell in local mode against the prepared bundle |
| `bun run server:build` | Build the Mixchat bundle and prepare it (path patching) |
| `bun run tauri:prepare` | Full prep: server build, client assets, jsdom, compiled Bun sidecar |
| `bun run tauri:build` | Installer for the host platform (NSIS on Windows, AppImage on Linux, DMG on macOS) |
| `bun run tauri:build:portable` | Portable zip for the host platform |
| `bun run tauri:build:portable:win` | Cross-build the Windows portable zip from Linux (Docker) |
| `bun run release` | Windows: prepare once, build installer and portable, verify artifacts |
| `bun run release:linux` | Linux: prepare once, build AppImage, verify artifact |
| `bun run release:macos` | macOS: prepare once, build app and DMG, verify artifacts |
| `bun run check:secrets` | Run the secret guard on demand |
| `cargo check` / `cargo test` | Verify and test the Rust shell (inside `src-tauri/`) |

## Project structure
- `scripts/` - build pipeline (Mixchat bundle, path patching, client resources, Bun runtime fetch and compiled sidecar, secret guard, updater manifest, portable packaging, release orchestration)
- `src-tauri/src/lib.rs` - app setup, custom tab-strip protocol, Twitch/about child windows, navigation policy for external URLs
- `src-tauri/src/tabs.rs` - workspace windows, tab strip, one content webview per tab, native mute, tab/window commands and shortcuts
- `src-tauri/src/server.rs` - sidecar spawn, health check, restart loop, shutdown
- `src-tauri/src/config.rs` - env loading, sidecar env allowlist, packaged-mode hardening
- `src-tauri/src/menu.rs` - custom HTML menu overlay (`show_menu`), the `show_context_menu` / `menu_action` / `read_clipboard_text` commands, and the flat menu item list
- `src-tauri/src/downloads.rs` - takes over same-origin downloads, streams them to the Downloads folder with webview cookies, and serves the progress/panel commands
- `src-tauri/src/downloads_ui.js` - injected download panel and anchor click interception, concatenated into the initialization script
- `src-tauri/src/alert_ui.js` - injected in-page alert and confirm, replacing the dialog plugin's denied `window.alert` / `window.confirm` overrides
- `src-tauri/src/menu_ui.js` - injected menu overlay (render, focus restore, modal keys, clipboard actions), concatenated into the initialization script
- `src-tauri/src/settings.rs` - user YouTube OAuth and TikTok sending credentials: validation, atomic storage, commands, and runtime overrides forwarded to the sidecar
- `src-tauri/src/tiktok_help.html` - static TikTok credentials setup guide opened in a child window
- `src-tauri/src/settings_ui.js` - injected credential dialog, concatenated into the initialization script
- `src-tauri/src/youtube_help.html` - static Google OAuth setup guide opened in a child window
- `src-tauri/src/updater.rs` - signed update checks, download progress, install and restart for NSIS, AppImage, macOS, and the portable zip
- `src-tauri/src/logger.rs` - sidecar log capture with redaction
- `src-tauri/capabilities/default.json` - intentionally `permissions: []`, the webview gets no core or plugin IPC, only the app's own commands (menu, downloads, tabs, and YouTube credential settings, allowed by default for local origins)
- `.github/workflows/release.yml` - Windows x64 (installer, portable), Linux x64 (AppImage), and macOS arm64 (DMG) CI, combined checksums, tag releases
