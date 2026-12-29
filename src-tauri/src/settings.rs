use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State};

use crate::server::ServerState;

pub const YOUTUBE_CREDENTIALS_FILE: &str = "youtube-credentials.json";
pub const TIKTOK_CREDENTIALS_FILE: &str = "tiktok-credentials.json";
pub const DEFAULT_TIKTOK_TARGET_IDC: &str = "useast1a";

/// User-supplied Google OAuth client used for YouTube (and Drive) sign-in.
/// Stored in the app data directory so it survives updates and portable moves.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct YoutubeCredentials {
    pub client_id: String,
    pub client_secret: String,
}

/// User-supplied TikTok sending credentials: Euler Stream API key, TikTok
/// session cookie, target datacenter, and the Twitch channel allowed to send.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TikTokCredentials {
    pub api_key: String,
    pub session_id: String,
    pub tt_target_idc: String,
    pub owner_twitch: String,
}

impl std::fmt::Debug for TikTokCredentials {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TikTokCredentials")
            .field("api_key", &"***")
            .field("session_id", &"***")
            .field("tt_target_idc", &self.tt_target_idc)
            .field("owner_twitch", &self.owner_twitch)
            .finish()
    }
}

impl std::fmt::Debug for YoutubeCredentials {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("YoutubeCredentials")
            .field("client_id", &self.client_id)
            .field("client_secret", &"***")
            .finish()
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct YoutubeCredentialsStatus {
    pub configured: bool,
    pub enabled: bool,
    pub client_id: Option<String>,
    pub has_client_secret: bool,
    pub managed_server: bool,
    pub redirect_uri: String,
    pub path: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TikTokCredentialsStatus {
    pub configured: bool,
    pub enabled: bool,
    pub has_api_key: bool,
    pub has_session_id: bool,
    pub tt_target_idc: Option<String>,
    pub owner_twitch: Option<String>,
    pub managed_server: bool,
    pub path: String,
}

pub struct TikTokSettingsState {
    path: PathBuf,
    credentials: Mutex<Option<TikTokCredentials>>,
    managed_server: bool,
    enabled: bool,
}

impl TikTokSettingsState {
    pub fn new(
        path: PathBuf,
        managed_server: bool,
        enabled: bool,
        credentials: Option<TikTokCredentials>,
    ) -> Self {
        Self {
            path,
            credentials: Mutex::new(credentials),
            managed_server,
            enabled,
        }
    }

    fn status(&self) -> TikTokCredentialsStatus {
        let guard = self.credentials.lock().unwrap();
        let credentials = guard.as_ref();
        TikTokCredentialsStatus {
            configured: credentials.is_some(),
            enabled: self.enabled,
            has_api_key: credentials.is_some_and(|value| !value.api_key.is_empty()),
            has_session_id: credentials.is_some_and(|value| !value.session_id.is_empty()),
            tt_target_idc: credentials.map(|value| value.tt_target_idc.clone()),
            owner_twitch: credentials.map(|value| value.owner_twitch.clone()),
            managed_server: self.managed_server,
            path: self.path.to_string_lossy().to_string(),
        }
    }
}

pub struct SettingsState {
    path: PathBuf,
    credentials: Mutex<Option<YoutubeCredentials>>,
    managed_server: bool,
    enabled: bool,
    redirect_uri: String,
}

impl SettingsState {
    pub fn new(
        path: PathBuf,
        managed_server: bool,
        enabled: bool,
        redirect_uri: String,
        credentials: Option<YoutubeCredentials>,
    ) -> Self {
        Self {
            path,
            credentials: Mutex::new(credentials),
            managed_server,
            enabled,
            redirect_uri,
        }
    }

    fn status(&self) -> YoutubeCredentialsStatus {
        let guard = self.credentials.lock().unwrap();
        let credentials = guard.as_ref();
        YoutubeCredentialsStatus {
            configured: credentials.is_some(),
            enabled: self.enabled,
            client_id: credentials.map(|value| value.client_id.clone()),
            has_client_secret: credentials.is_some_and(|value| !value.client_secret.is_empty()),
            managed_server: self.managed_server,
            redirect_uri: self.redirect_uri.clone(),
            path: self.path.to_string_lossy().to_string(),
        }
    }
}

/// Read the optional settings file. Missing or malformed files mean "use the
/// credentials baked into the app". Never surface the secret in logs.
pub fn load_credentials(path: &Path) -> Option<YoutubeCredentials> {
    let raw = fs::read_to_string(path).ok()?;
    let credentials: YoutubeCredentials = serde_json::from_str(&raw).ok()?;
    validate(&credentials.client_id, &credentials.client_secret).ok()?;
    Some(YoutubeCredentials {
        client_id: credentials.client_id.trim().to_string(),
        client_secret: credentials.client_secret.trim().to_string(),
    })
}

fn validate(client_id: &str, client_secret: &str) -> Result<(String, String), String> {
    let client_id = client_id.trim();
    let client_secret = client_secret.trim();
    if client_id.is_empty() {
        return Err("Enter a Google OAuth client ID.".to_string());
    }
    if client_secret.is_empty() {
        return Err("Enter the Google OAuth client secret.".to_string());
    }
    if client_id.len() > 512 || client_secret.len() > 512 {
        return Err("The client ID or secret is too long.".to_string());
    }
    if !client_id.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Err("The client ID contains invalid characters.".to_string());
    }
    if !client_secret.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Err("The client secret contains invalid characters.".to_string());
    }
    Ok((client_id.to_string(), client_secret.to_string()))
}

fn write_private_json<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| "The settings path has no parent directory.".to_string())?;
    fs::create_dir_all(parent)
        .map_err(|error| format!("cannot create settings directory: {error}"))?;

    let temporary = path.with_extension("json.tmp");
    let json = serde_json::to_string_pretty(value)
        .map_err(|error| format!("cannot serialize credentials: {error}"))?;
    {
        let mut file = fs::OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .open(&temporary)
            .map_err(|error| format!("cannot write credentials: {error}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(fs::Permissions::from_mode(0o600))
                .map_err(|error| format!("cannot restrict credentials file: {error}"))?;
        }
        file.write_all(json.as_bytes())
            .map_err(|error| format!("cannot write credentials: {error}"))?;
        file.write_all(b"\n")
            .map_err(|error| format!("cannot write credentials: {error}"))?;
        file.sync_all()
            .map_err(|error| format!("cannot write credentials: {error}"))?;
    }
    fs::rename(&temporary, path).map_err(|error| format!("cannot save credentials: {error}"))
}

fn save_credentials(
    path: &Path,
    client_id: &str,
    client_secret: &str,
) -> Result<YoutubeCredentials, String> {
    let (client_id, client_secret) = validate(client_id, client_secret)?;
    let credentials = YoutubeCredentials {
        client_id,
        client_secret,
    };
    write_private_json(path, &credentials)?;
    Ok(credentials)
}

fn clear_credentials(path: &Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("cannot remove credentials: {error}")),
    }
}

fn validate_tiktok(
    api_key: &str,
    session_id: &str,
    tt_target_idc: &str,
    owner_twitch: &str,
) -> Result<TikTokCredentials, String> {
    let api_key = api_key.trim();
    if api_key.is_empty() {
        return Err("Enter an Euler Stream API key.".to_string());
    }
    if api_key.len() > 512 {
        return Err("The Euler Stream API key is too long.".to_string());
    }
    if !api_key.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Err("The Euler Stream API key contains invalid characters.".to_string());
    }

    let session_id = session_id.trim();
    let session_id = session_id
        .strip_prefix("sessionid=")
        .unwrap_or(session_id)
        .trim();
    if session_id.is_empty() {
        return Err("Enter the TikTok session ID.".to_string());
    }
    if session_id.len() > 4096 {
        return Err("The TikTok session ID is too long.".to_string());
    }
    if !session_id.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Err("The TikTok session ID contains invalid characters.".to_string());
    }

    let tt_target_idc = tt_target_idc.trim();
    let tt_target_idc = if tt_target_idc.is_empty() {
        DEFAULT_TIKTOK_TARGET_IDC.to_string()
    } else {
        if tt_target_idc.len() > 64 {
            return Err("The TikTok target IDC is too long.".to_string());
        }
        if !tt_target_idc.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.')
        }) {
            return Err("The TikTok target IDC contains invalid characters.".to_string());
        }
        tt_target_idc.to_string()
    };

    let owner_twitch = owner_twitch
        .trim()
        .trim_start_matches('@')
        .to_ascii_lowercase();
    if owner_twitch.is_empty() {
        return Err("Enter the owner Twitch login.".to_string());
    }
    if owner_twitch.len() > 25
        || !owner_twitch
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
    {
        return Err(
            "Enter a valid Twitch login (up to 25 letters, numbers, or underscores).".to_string(),
        );
    }

    Ok(TikTokCredentials {
        api_key: api_key.to_string(),
        session_id: session_id.to_string(),
        tt_target_idc,
        owner_twitch,
    })
}

/// Read the optional TikTok credentials file. Missing or malformed files mean
/// TikTok sending stays disabled. Never surface secrets in logs.
pub fn load_tiktok_credentials(path: &Path) -> Option<TikTokCredentials> {
    let raw = fs::read_to_string(path).ok()?;
    let credentials: TikTokCredentials = serde_json::from_str(&raw).ok()?;
    validate_tiktok(
        &credentials.api_key,
        &credentials.session_id,
        &credentials.tt_target_idc,
        &credentials.owner_twitch,
    )
    .ok()
}

fn save_tiktok_credentials(
    path: &Path,
    api_key: &str,
    session_id: &str,
    tt_target_idc: &str,
    owner_twitch: &str,
) -> Result<TikTokCredentials, String> {
    let credentials = validate_tiktok(api_key, session_id, tt_target_idc, owner_twitch)?;
    write_private_json(path, &credentials)?;
    Ok(credentials)
}

#[tauri::command]
pub fn youtube_credentials_status(state: State<'_, SettingsState>) -> YoutubeCredentialsStatus {
    state.status()
}

/// Step-by-step guide for creating a Google OAuth client. The page is compiled
/// into the shell so it works without visiting the Mixchat website. The
/// credentials URL is an app-origin marker the help window intercepts.
pub fn help_html(redirect_uri: &str, credentials_url: &str) -> String {
    include_str!("youtube_help.html")
        .replace("{{REDIRECT_URI}}", &escape_html(redirect_uri))
        .replace("{{CREDENTIALS_URL}}", &escape_html(credentials_url))
}

fn escape_html(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(character),
        }
    }
    out
}

#[tauri::command]
pub fn youtube_credentials_help(app: AppHandle) -> Result<(), String> {
    if crate::config::twitch_only() {
        return Err("YouTube integrations are disabled in this build.".to_string());
    }
    crate::open_youtube_help(&app).map_err(|error| error.to_string())
}

#[tauri::command]
pub fn youtube_credentials_save(
    state: State<'_, SettingsState>,
    server: State<'_, std::sync::Arc<ServerState>>,
    client_id: String,
    client_secret: String,
) -> Result<YoutubeCredentialsStatus, String> {
    if !state.enabled {
        return Err("YouTube integrations are disabled in this build.".to_string());
    }
    let credentials = save_credentials(&state.path, &client_id, &client_secret)?;
    *state.credentials.lock().unwrap() = Some(credentials.clone());
    server.set_youtube_credentials(Some(credentials.client_id), Some(credentials.client_secret));
    server.log_info("applying custom YouTube OAuth client");
    server.restart();
    Ok(state.status())
}

#[tauri::command]
pub fn youtube_credentials_clear(
    state: State<'_, SettingsState>,
    server: State<'_, std::sync::Arc<ServerState>>,
) -> Result<YoutubeCredentialsStatus, String> {
    if !state.enabled {
        return Err("YouTube integrations are disabled in this build.".to_string());
    }
    clear_credentials(&state.path)?;
    *state.credentials.lock().unwrap() = None;
    server.set_youtube_credentials(None, None);
    server.log_info("restoring built-in YouTube OAuth client");
    server.restart();
    Ok(state.status())
}

#[tauri::command]
pub fn tiktok_credentials_status(
    state: State<'_, TikTokSettingsState>,
) -> TikTokCredentialsStatus {
    state.status()
}

#[tauri::command]
pub fn tiktok_credentials_help(app: AppHandle) -> Result<(), String> {
    if crate::config::twitch_only() {
        return Err("TikTok integrations are disabled in this build.".to_string());
    }
    crate::open_tiktok_help(&app).map_err(|error| error.to_string())
}

#[tauri::command]
pub fn tiktok_credentials_save(
    state: State<'_, TikTokSettingsState>,
    server: State<'_, std::sync::Arc<ServerState>>,
    api_key: String,
    session_id: String,
    tt_target_idc: String,
    owner_twitch: String,
) -> Result<TikTokCredentialsStatus, String> {
    if !state.enabled {
        return Err("TikTok integrations are disabled in this build.".to_string());
    }
    let credentials =
        save_tiktok_credentials(&state.path, &api_key, &session_id, &tt_target_idc, &owner_twitch)?;
    *state.credentials.lock().unwrap() = Some(credentials.clone());
    server.set_tiktok_credentials(Some(&credentials));
    server.log_info("applying custom TikTok credentials");
    server.restart();
    Ok(state.status())
}

#[tauri::command]
pub fn tiktok_credentials_clear(
    state: State<'_, TikTokSettingsState>,
    server: State<'_, std::sync::Arc<ServerState>>,
) -> Result<TikTokCredentialsStatus, String> {
    if !state.enabled {
        return Err("TikTok integrations are disabled in this build.".to_string());
    }
    clear_credentials(&state.path)?;
    *state.credentials.lock().unwrap() = None;
    server.set_tiktok_credentials(None);
    server.log_info("clearing saved TikTok credentials");
    server.restart();
    Ok(state.status())
}

/// Step-by-step guide for Euler Stream, the TikTok session cookie, and the
/// owner Twitch login. The credentials URL is an app-origin marker the help
/// window intercepts.
pub fn tiktok_help_html(credentials_url: &str) -> String {
    include_str!("tiktok_help.html").replace("{{CREDENTIALS_URL}}", &escape_html(credentials_url))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_and_trims_credentials() {
        let (id, secret) = validate("  client-id  ", "  secret  ").expect("valid");
        assert_eq!(id, "client-id");
        assert_eq!(secret, "secret");
    }

    #[test]
    fn rejects_empty_credentials() {
        assert!(validate("", "secret").is_err());
        assert!(validate("client-id", "").is_err());
        assert!(validate("", "").is_err());
    }

    #[test]
    fn rejects_control_characters() {
        assert!(validate("client\nid", "secret").is_err());
        assert!(validate("client-id", "sec ret").is_err());
    }

    #[test]
    fn saves_loads_and_clears_credentials() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join(YOUTUBE_CREDENTIALS_FILE);

        let saved = save_credentials(&path, "client-id", "client-secret").expect("save");
        assert_eq!(saved.client_id, "client-id");
        assert_eq!(saved.client_secret, "client-secret");

        let loaded = load_credentials(&path).expect("load");
        assert_eq!(loaded.client_id, "client-id");
        assert_eq!(loaded.client_secret, "client-secret");

        clear_credentials(&path).expect("clear");
        assert!(load_credentials(&path).is_none());
        clear_credentials(&path).expect("clear twice");
    }

    #[test]
    fn invalid_files_are_ignored() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join(YOUTUBE_CREDENTIALS_FILE);
        fs::write(&path, "{not json").expect("write");
        assert!(load_credentials(&path).is_none());
    }

    #[test]
    fn tiktok_credentials_validate_and_normalize() {
        let credentials = validate_tiktok(
            "  euler-key  ",
            "  sessionid=abc123  ",
            "",
            "  @Streamer_1 ",
        )
        .expect("valid");
        assert_eq!(credentials.api_key, "euler-key");
        assert_eq!(credentials.session_id, "abc123");
        assert_eq!(credentials.tt_target_idc, DEFAULT_TIKTOK_TARGET_IDC);
        assert_eq!(credentials.owner_twitch, "streamer_1");
    }

    #[test]
    fn tiktok_credentials_reject_missing_or_invalid_values() {
        assert!(validate_tiktok("", "session", "", "owner").is_err());
        assert!(validate_tiktok("key", "", "", "owner").is_err());
        assert!(validate_tiktok("key", "session", "", "").is_err());
        assert!(validate_tiktok("key part", "session", "", "owner").is_err());
        assert!(validate_tiktok("key", "ses sion", "", "owner").is_err());
        assert!(validate_tiktok("key", "session", "bad idc", "owner").is_err());
        assert!(validate_tiktok("key", "session", "", "bad-login!").is_err());
    }

    #[test]
    fn tiktok_credentials_save_load_and_clear() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join(TIKTOK_CREDENTIALS_FILE);

        let saved = save_tiktok_credentials(&path, "key", "session", "useast2a", "owner")
            .expect("save");
        assert_eq!(saved.api_key, "key");
        assert_eq!(saved.session_id, "session");
        assert_eq!(saved.tt_target_idc, "useast2a");

        let loaded = load_tiktok_credentials(&path).expect("load");
        assert_eq!(loaded.api_key, "key");
        assert_eq!(loaded.session_id, "session");
        assert_eq!(loaded.owner_twitch, "owner");

        clear_credentials(&path).expect("clear");
        assert!(load_tiktok_credentials(&path).is_none());
    }

    #[test]
    fn tiktok_debug_redacts_secrets() {
        let credentials = TikTokCredentials {
            api_key: "api-secret".to_string(),
            session_id: "session-secret".to_string(),
            tt_target_idc: "useast1a".to_string(),
            owner_twitch: "owner".to_string(),
        };
        let rendered = format!("{credentials:?}");
        assert!(!rendered.contains("api-secret"));
        assert!(!rendered.contains("session-secret"));
        assert!(rendered.contains("useast1a"));
    }

    #[test]
    fn tiktok_help_page_embeds_escaped_link() {
        let html = tiktok_help_html("http://localhost:3000/desktop/tiktok-credentials?a=1&b=<x>");
        assert!(html.contains(
            "http://localhost:3000/desktop/tiktok-credentials?a=1&amp;b=&lt;x&gt;"
        ));
        assert!(!html.contains("{{CREDENTIALS_URL}}"));
        assert!(html.contains("eulerstream.com"));
    }

    #[test]
    fn help_page_embeds_escaped_links() {
        let html = help_html(
            "http://localhost:3000/auth/youtube/callback?a=1&b=<x>",
            "http://localhost:3000/desktop/youtube-credentials?a=1&b=<x>",
        );
        assert!(html.contains("http://localhost:3000/auth/youtube/callback?a=1&amp;b=&lt;x&gt;"));
        assert!(html.contains(
            "http://localhost:3000/desktop/youtube-credentials?a=1&amp;b=&lt;x&gt;"
        ));
        assert!(!html.contains("{{REDIRECT_URI}}"));
        assert!(!html.contains("{{CREDENTIALS_URL}}"));
        assert!(html.contains("console.cloud.google.com"));
    }
}
