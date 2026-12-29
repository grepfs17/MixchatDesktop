use std::collections::HashMap;
use std::error::Error;
use std::path::{Path, PathBuf};

use tauri::{AppHandle, Manager};

use crate::settings::{
    load_credentials, load_tiktok_credentials, TikTokCredentials, YoutubeCredentials,
    TIKTOK_CREDENTIALS_FILE, YOUTUBE_CREDENTIALS_FILE,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Dev,
    Local,
    Packaged,
}

impl Mode {
    fn resolve(value: Option<String>) -> Self {
        match value.as_deref() {
            Some("dev") => Mode::Dev,
            Some("local") => Mode::Local,
            Some("packaged") => Mode::Packaged,
            _ if cfg!(debug_assertions) => Mode::Dev,
            _ => Mode::Packaged,
        }
    }
}

/// Whether this build disables Google/YouTube. `build.rs` reads
/// `PUBLIC_TWITCH_ONLY` from `.env.desktop` so the shell and the sidecar bundle
/// agree on the build-time flag.
pub fn twitch_only() -> bool {
    option_env!("MIXCHAT_TWITCH_ONLY") == Some("true")
}

#[derive(Clone, Debug)]
pub struct AppConfig {
    pub mode: Mode,
    pub host: String,
    pub port: u16,
    pub url: String,
    pub data_dir: PathBuf,
    pub log_dir: PathBuf,
    pub youtube_credentials_path: PathBuf,
    /// Complete saved pair loaded at startup. `ServerState` seeds its runtime
    /// environment from this, then the menu commands update that live copy.
    pub youtube_credentials: Option<YoutubeCredentials>,
    pub tiktok_credentials_path: PathBuf,
    /// User-supplied TikTok sending credentials. Applied as runtime environment
    /// on the sidecar so secrets never enter the compiled bundle.
    pub tiktok_credentials: Option<TikTokCredentials>,
    pub client_dir: Option<PathBuf>,
    /// Environment values the server must receive. The child inherits the
    /// process environment, so this only contains file values and overrides.
    pub env: HashMap<String, String>,
}

impl AppConfig {
    pub fn load(app: &AppHandle) -> Result<Self, Box<dyn Error>> {
        // Portable builds override the app directories with a relative path
        // such as ./app-data. Anchor it to the executable so the server cwd
        // does not depend on where the app was launched from.
        let data_dir = exe_anchored(app.path().app_data_dir()?);
        let log_dir = exe_anchored(app.path().app_log_dir()?);
        std::fs::create_dir_all(&data_dir)?;
        std::fs::create_dir_all(&log_dir)?;
        let youtube_credentials_path = data_dir.join(YOUTUBE_CREDENTIALS_FILE);
        let tiktok_credentials_path = data_dir.join(TIKTOK_CREDENTIALS_FILE);

        // `.env` search order. The repository (CARGO_MANIFEST_DIR) and cwd
        // candidates are debug-only: a release binary must not read a planted
        // `.env` from the build machine's source tree or the launch directory
        // (classic hijack vector next to a signed executable).
        let mut env_candidates: Vec<Option<PathBuf>> = vec![
            std::env::var_os("MIXCHAT_CONFIG").map(PathBuf::from),
        ];
        #[cfg(debug_assertions)]
        {
            env_candidates.push(
                PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .parent()
                    .map(Path::to_path_buf)
                    .map(|root| root.join(".env")),
            );
        }
        env_candidates.extend([
            Some(data_dir.join(".env")),
            app.path()
                .app_config_dir()
                .ok()
                .map(|p| exe_anchored(p).join(".env")),
            std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(|d| d.join(".env"))),
        ]);
        #[cfg(debug_assertions)]
        {
            env_candidates.push(std::env::current_dir().ok().map(|p| p.join(".env")));
        }
        let file_env = load_first_env_file(&env_candidates);

        let setting = |key: &str| {
            std::env::var(key)
                .ok()
                .or_else(|| file_env.get(key).cloned())
        };

        let mode = Mode::resolve(setting("MIXCHAT_MODE"));
        let mut host = setting("MIXCHAT_HOST").unwrap_or_else(|| "127.0.0.1".to_string());
        let port = setting("MIXCHAT_PORT")
            .and_then(|value| value.parse::<u16>().ok())
            .unwrap_or(3000);

        // Packaged builds must not expose the local server to the LAN by
        // accident: privileged endpoints (/api/desktop/open, auth handoff)
        // assume a loopback-only peer.
        if mode == Mode::Packaged {
            if !is_loopback_host(&host) {
                eprintln!(
                    "[mixchat] MIXCHAT_HOST={host} is not loopback; forcing 127.0.0.1 in packaged mode"
                );
                host = "127.0.0.1".to_string();
            }
            // Bind a literal address so the sidecar and the loopback origin
            // guard agree on exactly one address.
            if host.eq_ignore_ascii_case("localhost") {
                host = "127.0.0.1".to_string();
            }
        }

        let url = setting("MIXCHAT_URL")
            .unwrap_or_else(|| format!("http://localhost:{port}"));

        if mode == Mode::Packaged {
            validate_packaged_url(&url, port)?;
        }

        let client_dir = match mode {
            Mode::Dev => None,
            Mode::Local => {
                // Local mode only runs from a source checkout (bun start /
                // tauri dev). Resolve the repo root without embedding the
                // build machine's absolute path in release binaries.
                #[cfg(debug_assertions)]
                let project_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .parent()
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| PathBuf::from("."));
                #[cfg(not(debug_assertions))]
                let project_root = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
                Some(
                    project_root
                        .join("build")
                        .join("mixchat")
                        .join("dist")
                        .join("client"),
                )
            }
            Mode::Packaged => {
                // Portable builds keep resources next to the executable,
                // while Linux packages install them under /usr/lib. Prefer the
                // adjacent copy when it exists.
                let adjacent = std::env::current_exe()
                    .ok()
                    .and_then(|exe| exe.parent().map(Path::to_path_buf))
                    .map(|dir| {
                        dir.join("mixchat")
                            .join("dist")
                            .join("client")
                    })
                    .filter(|path| path.is_dir());

                Some(match adjacent {
                    Some(path) => path,
                    None => app
                        .path()
                        .resource_dir()?
                        .join("mixchat")
                        .join("dist")
                        .join("client"),
                })
            }
        };

        // File values fill gaps. The child inherits process env, so anything
        // already exported must not be overwritten here.
        //
        // Only allowlisted keys from `.env` files are forwarded: a planted
        // file could otherwise set NODE_OPTIONS / BUN_OPTIONS / LD_PRELOAD /
        // OPENSSL_CONF and execute code inside the sidecar under a clean binary.
        let mut env: HashMap<String, String> = file_env
            .into_iter()
            .filter(|(key, value)| {
                std::env::var_os(key).is_none() && is_sidecar_env_key(key) && !value.is_empty()
            })
            .collect();

        env.insert("PORT".to_string(), port.to_string());
        env.insert("HOST".to_string(), host.clone());
        env.insert("NODE_ENV".to_string(), "production".to_string());

        if !env.contains_key("ORIGIN") && std::env::var_os("ORIGIN").is_none() {
            env.insert("ORIGIN".to_string(), format!("http://localhost:{port}"));
        }

        // A user-supplied Google OAuth client replaces the values baked into
        // the server bundle. It is applied as runtime environment by
        // `ServerState` so clearing it later restores the baked values.
        let youtube_credentials = load_credentials(&youtube_credentials_path);
        let tiktok_credentials = load_tiktok_credentials(&tiktok_credentials_path);

        let song_queue = data_dir.join("song-queue");
        let wheel = data_dir.join("wheel");
        let stream_tools = data_dir.join("stream-tools");
        std::fs::create_dir_all(&song_queue)?;
        std::fs::create_dir_all(&wheel)?;
        std::fs::create_dir_all(&stream_tools)?;
        env.insert(
            "MIXCHAT_SONG_QUEUE_DIR".to_string(),
            song_queue.to_string_lossy().to_string(),
        );
        env.insert(
            "MIXCHAT_WHEEL_DIR".to_string(),
            wheel.to_string_lossy().to_string(),
        );
        env.insert(
            "MIXCHAT_STREAM_TOOLS_DIR".to_string(),
            stream_tools.to_string_lossy().to_string(),
        );

        Ok(Self {
            mode,
            host,
            port,
            url,
            data_dir,
            log_dir,
            youtube_credentials_path,
            youtube_credentials,
            tiktok_credentials_path,
            tiktok_credentials,
            client_dir,
            env,
        })
    }

    /// The window origin host and port. The host has IPv6 brackets removed.
    pub fn url_host(&self) -> Option<(String, u16)> {
        let parsed = tauri::Url::parse(&self.url).ok()?;
        let host = parsed
            .host_str()?
            .trim_start_matches('[')
            .trim_end_matches(']')
            .to_string();
        let port = parsed.port_or_known_default()?;
        Some((host, port))
    }
}

pub(crate) fn exe_anchored(path: PathBuf) -> PathBuf {
    if path.is_absolute() {
        return path;
    }
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join(&path)))
        .unwrap_or(path)
}

pub(crate) fn is_loopback_host(host: &str) -> bool {
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    host.parse::<std::net::IpAddr>()
        .map(|ip| ip.is_loopback())
        .unwrap_or(false)
}

/// A packaged build must load a loopback window origin on the server's port.
/// The loopback origin guard owns the address family the sidecar did not bind.
fn validate_packaged_url(url: &str, port: u16) -> Result<(), String> {
    let parsed = tauri::Url::parse(url)
        .map_err(|error| format!("invalid MIXCHAT_URL {url}: {error}"))?;
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return Err(format!(
            "MIXCHAT_URL must use http or https, got {}",
            parsed.scheme()
        ));
    }
    let host = parsed
        .host_str()
        .ok_or_else(|| "MIXCHAT_URL has no host".to_string())?
        .trim_start_matches('[')
        .trim_end_matches(']');
    if !is_loopback_host(host) {
        return Err(format!(
            "MIXCHAT_URL host {host} is not loopback in packaged mode"
        ));
    }
    let url_port = parsed.port_or_known_default().unwrap_or(port);
    if url_port != port {
        return Err(format!(
            "MIXCHAT_URL port {url_port} must match MIXCHAT_PORT {port}"
        ));
    }
    Ok(())
}

/// Keys from `.env` files that may be forwarded to the Bun sidecar.
///
/// The child also inherits the process environment; this allowlist only
/// gates values loaded from disk so a planted `.env` cannot inject
/// interpreters (`NODE_OPTIONS`, `BUN_OPTIONS`, `LD_PRELOAD`, `OPENSSL_CONF`, …).
fn is_sidecar_env_key(key: &str) -> bool {
    const DENIED_PREFIXES: &[&str] = &[
        "NODE_",
        "BUN_",
        "LD_",
        "DYLD_",
        "OPENSSL_",
        "PYTHON",
        "PERL5",
        "RUBYOPT",
        "BASH_ENV",
        "GIT_",
        "SSH_",
        "SSLKEYLOGFILE",
    ];
    if key != "NODE_ENV" && DENIED_PREFIXES.iter().any(|p| key.starts_with(p)) {
        return false;
    }

    const ALLOWED: &[&str] = &[
        "ORIGIN",
        "PORT",
        "HOST",
        "NODE_ENV",
        "PUBLIC_APP_PLATFORM",
        "PUBLIC_TWITCH_CLIENT_ID",
        "PUBLIC_TWITCH_ONLY",
        "PUBLIC_YOUTUBE_CLIENT_ID",
        "YOUTUBE_CLIENT_SECRET",
        "ASTRO_NODE_AUTOSTART",
        "ASTRO_NODE_LOGGING",
        "DEBUG",
        "TRACE_DEPRECATION",
        "NO_DEPRECATION",
        "SERVER_CERT_PATH",
        "SERVER_KEY_PATH",
        "MIXCHAT_SONG_QUEUE_DIR",
        "MIXCHAT_WHEEL_DIR",
        "MIXCHAT_STREAM_TOOLS_DIR",
        "TIKTOK_API_KEY",
        "TIKTOK_SESSION_ID",
        "TIKTOK_TT_TARGET_IDC",
        "TIKTOK_OWNER_TWITCH",
    ];
    if ALLOWED.contains(&key) {
        return true;
    }
    // YouTube InnerTube tuning and other shell-owned runtime knobs.
    key.starts_with("YT_")
}

fn load_first_env_file(candidates: &[Option<PathBuf>]) -> HashMap<String, String> {
    for candidate in candidates.iter().flatten() {
        if !candidate.is_file() {
            continue;
        }
        let iter = match dotenvy::from_path_iter(candidate) {
            Ok(iter) => iter,
            Err(_) => continue,
        };
        return iter.filter_map(Result::ok).collect();
    }
    HashMap::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_sets_twitch_only_flag() {
        assert!(option_env!("MIXCHAT_TWITCH_ONLY").is_some());
    }

    #[test]
    fn allowlist_accepts_server_keys() {
        assert!(is_sidecar_env_key("ORIGIN"));
        assert!(is_sidecar_env_key("YT_DEBUG"));
        assert!(is_sidecar_env_key("YT_POTOKEN"));
        assert!(is_sidecar_env_key("NODE_ENV"));
        assert!(is_sidecar_env_key("MIXCHAT_SONG_QUEUE_DIR"));
        assert!(is_sidecar_env_key("PUBLIC_YOUTUBE_CLIENT_ID"));
        assert!(is_sidecar_env_key("YOUTUBE_CLIENT_SECRET"));
        assert!(is_sidecar_env_key("TIKTOK_API_KEY"));
        assert!(is_sidecar_env_key("TIKTOK_SESSION_ID"));
        assert!(is_sidecar_env_key("TIKTOK_TT_TARGET_IDC"));
        assert!(is_sidecar_env_key("TIKTOK_OWNER_TWITCH"));
    }

    #[test]
    fn allowlist_rejects_code_execution_keys() {
        assert!(!is_sidecar_env_key("NODE_OPTIONS"));
        assert!(!is_sidecar_env_key("NODE_REPL_EXTERNAL_MODULE"));
        assert!(!is_sidecar_env_key("BUN_OPTIONS"));
        assert!(!is_sidecar_env_key("BUN_INSTALL_CACHE_DIR"));
        assert!(!is_sidecar_env_key("MIXCHAT_CLIENT_DIR"));
        assert!(!is_sidecar_env_key("LD_PRELOAD"));
        assert!(!is_sidecar_env_key("LD_LIBRARY_PATH"));
        assert!(!is_sidecar_env_key("DYLD_INSERT_LIBRARIES"));
        assert!(!is_sidecar_env_key("OPENSSL_CONF"));
        assert!(!is_sidecar_env_key("BASH_ENV"));
        assert!(!is_sidecar_env_key("PYTHONSTARTUP"));
        assert!(!is_sidecar_env_key("SSLKEYLOGFILE"));
        assert!(!is_sidecar_env_key("RANDOM_EVIL_KEY"));
    }

    #[test]
    fn loopback_detection() {
        assert!(is_loopback_host("127.0.0.1"));
        assert!(is_loopback_host("localhost"));
        assert!(is_loopback_host("::1"));
        assert!(is_loopback_host("127.5.5.5"));
        assert!(!is_loopback_host("0.0.0.0"));
        assert!(!is_loopback_host("192.168.1.10"));
        assert!(!is_loopback_host("example.com"));
    }

    /// The portable override must keep the WebView2 profile (login cookies)
    /// on the OS default path so sign-in survives re-extracting the zip.
    #[test]
    fn portable_override_keeps_webview_data_stable() {
        let raw = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tauri.portable.conf.json"),
        )
        .expect("read tauri.portable.conf.json");
        let value: serde_json::Value = serde_json::from_str(&raw).expect("parse portable config");
        let override_value = value
            .get("app")
            .and_then(|app| app.get("appDirectoriesOverride"))
            .cloned()
            .expect("appDirectoriesOverride present");
        let parsed: tauri::utils::config::AppDirectoriesOverride =
            serde_json::from_value(override_value).expect("valid AppDirectoriesOverride");
        match parsed {
            tauri::utils::config::AppDirectoriesOverride::Directories(dirs) => {
                assert!(
                    dirs.local_data.is_none(),
                    "localData must stay unset so the webview profile uses %LOCALAPPDATA%"
                );
                assert_eq!(dirs.config.as_deref(), Some(Path::new("./app-data")));
                assert_eq!(dirs.data.as_deref(), Some(Path::new("./app-data")));
                assert_eq!(dirs.cache.as_deref(), Some(Path::new("./app-data/caches")));
                assert_eq!(dirs.log.as_deref(), Some(Path::new("./app-data/logs")));
            }
            other => panic!("expected Directories override, got {other:?}"),
        }
    }

    #[test]
    fn packaged_url_accepts_loopback_hosts() {
        assert!(validate_packaged_url("http://localhost:3000", 3000).is_ok());
        assert!(validate_packaged_url("http://127.0.0.1:3000", 3000).is_ok());
        assert!(validate_packaged_url("http://[::1]:3000", 3000).is_ok());
    }

    #[test]
    fn packaged_url_rejects_remote_host() {
        assert!(validate_packaged_url("http://example.com:3000", 3000).is_err());
        assert!(validate_packaged_url("https://evil.test:3000", 3000).is_err());
    }

    #[test]
    fn packaged_url_rejects_port_mismatch() {
        assert!(validate_packaged_url("http://localhost:4000", 3000).is_err());
    }
}
