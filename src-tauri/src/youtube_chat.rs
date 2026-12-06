use std::collections::HashMap;
use std::sync::Mutex;

use tauri::webview::{NewWindowResponse, WebviewBuilder};
use tauri::{
    AppHandle, LogicalPosition, LogicalSize, Manager, PhysicalPosition, Runtime, Webview,
    WebviewUrl, Window, WindowEvent,
};

use crate::tabs::TAB_BAR_HEIGHT;

/// Window and webview labels for the overlay. They must not match the
/// `main`/`window-*` capability windows, so the remote page gets no IPC.
const OVERLAY_PREFIX: &str = "ytchat";
const MAX_VIDEO_ID: usize = 64;

/// Safari identifies WebKit webviews (Linux and macOS) as a supported browser,
/// which keeps Google from rejecting the sign-in page. WebView2 on Windows
/// already sends Edge's user agent and client hints, so it is left alone.
#[cfg(not(target_os = "windows"))]
const YOUTUBE_LOGIN_UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.4.1 Safari/605.1.15";

#[derive(Clone, Copy, Debug, PartialEq)]
struct PanelRect {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

impl PanelRect {
    fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x: sanitize(x, 0.0),
            y: sanitize(y, 0.0),
            width: sanitize(width, 1.0).max(1.0),
            height: sanitize(height, 1.0).max(1.0),
        }
    }
}

fn sanitize(value: f64, fallback: f64) -> f64 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        fallback
    }
}

struct Overlay {
    window: String,
    webview: String,
    parent: String,
    video_id: String,
    rect: PanelRect,
}

/// One YouTube popout overlay per content webview, so each tab keeps its own
/// video and login page.
#[derive(Default)]
pub struct YouTubeChats {
    overlays: Mutex<HashMap<String, Overlay>>,
}

impl YouTubeChats {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Overlay>> {
        self.overlays
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }
}

#[tauri::command(async)]
pub fn youtube_chat_sync<R: Runtime>(
    app: AppHandle<R>,
    webview: Webview<R>,
    video_id: String,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
) -> Result<(), String> {
    if !valid_video_id(&video_id) {
        return Err("invalid YouTube video id".to_string());
    }
    let rect = PanelRect::new(x, y, width, height);
    let content = webview.label().to_string();

    let existing = {
        let state = app.state::<YouTubeChats>();
        let overlays = state.lock();
        overlays.get(&content).map(|overlay| {
            (
                overlay.window.clone(),
                overlay.webview.clone(),
                overlay.video_id.clone(),
            )
        })
    };

    if let Some((window_label, webview_label, old_video)) = existing {
        let Some(window) = app.get_window(&window_label) else {
            let state = app.state::<YouTubeChats>();
            state.lock().remove(&content);
            return create_overlay(&app, &webview, &content, &video_id, rect);
        };

        if old_video != video_id {
            let view = app
                .get_webview(&webview_label)
                .ok_or_else(|| "YouTube chat webview is gone".to_string())?;
            view.navigate(popout_url(&video_id)?)
                .map_err(|error| error.to_string())?;
        }

        let parent = webview.window();
        let (position, size) = overlay_geometry(&parent, rect);
        window
            .set_position(position)
            .map_err(|error| error.to_string())?;
        window.set_size(size).map_err(|error| error.to_string())?;
        {
            let state = app.state::<YouTubeChats>();
            let mut overlays = state.lock();
            if let Some(overlay) = overlays.get_mut(&content) {
                overlay.video_id = video_id;
                overlay.rect = rect;
            }
        }
        if crate::tabs::is_active_content(&app, &content) {
            let _ = window.show();
        }
        return Ok(());
    }

    create_overlay(&app, &webview, &content, &video_id, rect)
}

#[tauri::command]
pub fn youtube_chat_detach<R: Runtime>(app: AppHandle<R>, webview: Webview<R>) {
    detach_for_content(&app, webview.label());
}

fn create_overlay<R: Runtime>(
    app: &AppHandle<R>,
    content: &Webview<R>,
    content_label: &str,
    video_id: &str,
    rect: PanelRect,
) -> Result<(), String> {
    let parent = content.window();
    let parent_label = parent.label().to_string();
    let window_label = overlay_window_label(content_label);
    let webview_label = overlay_webview_label(content_label);

    if let Some(stale) = app.get_window(&window_label) {
        let _ = stale.close();
    }

    let (position, size) = overlay_geometry(&parent, rect);
    let url = popout_url(video_id)?;
    let navigation_app = app.clone();
    let popup_app = app.clone();
    let popup_label = webview_label.clone();

    let window = Window::builder(app, &window_label)
        .title("YouTube chat")
        .theme(Some(tauri::Theme::Dark))
        .decorations(false)
        // The shell owns the geometry. GTK ignores `set_size` on a
        // non-resizable window, so keep it resizable but undecorated.
        .resizable(true)
        .skip_taskbar(true)
        .shadow(false)
        .visible(false)
        .inner_size(size.width, size.height)
        .position(position.x, position.y)
        .parent(&parent)
        .map_err(|error| error.to_string())?
        .build()
        .map_err(|error| error.to_string())?;

    let builder = WebviewBuilder::new(&webview_label, WebviewUrl::External(url))
        .auto_resize()
        .on_navigation(move |target| allow_navigation(&navigation_app, target))
        .on_new_window(move |target, _| {
            // Keep Google's sign-in popups in the chat webview so they share
            // its cookie jar. YouTube and Google may also open watch or
            // consent pages as popups on their own, which must not launch the
            // system browser, so leave those alone. Unrelated links still go
            // to the real browser.
            if is_login_host(&target) {
                if let Some(view) = popup_app.get_webview(&popup_label) {
                    let _ = view.navigate(target);
                }
            } else if !is_youtube_or_google(&target) {
                crate::open_external_url(&popup_app, &target);
            }
            NewWindowResponse::Deny
        });
    #[cfg(not(target_os = "windows"))]
    let builder = builder.user_agent(YOUTUBE_LOGIN_UA);

    if let Err(error) = window.add_child(builder, LogicalPosition::new(0.0, 0.0), size) {
        let _ = window.close();
        return Err(error.to_string());
    }
    #[cfg(target_os = "linux")]
    if let Some(view) = app.get_webview(&webview_label) {
        crate::tabs::configure_linux_webview(&view, false);
    }

    let cleanup_app = app.clone();
    let cleanup_content = content_label.to_string();
    let cleanup_window = window_label.clone();
    window.on_window_event(move |event| {
        if matches!(event, WindowEvent::Destroyed) {
            if let Some(state) = cleanup_app.try_state::<YouTubeChats>() {
                let mut overlays = state.lock();
                if overlays
                    .get(&cleanup_content)
                    .is_some_and(|overlay| overlay.window == cleanup_window)
                {
                    overlays.remove(&cleanup_content);
                }
            }
        }
    });

    {
        let state = app.state::<YouTubeChats>();
        state.lock().insert(
            content_label.to_string(),
            Overlay {
                window: window_label,
                webview: webview_label,
                parent: parent_label,
                video_id: video_id.to_string(),
                rect,
            },
        );
    }

    if crate::tabs::is_active_content(app, content_label) {
        let _ = window.show();
        let _ = content.set_focus();
    }
    Ok(())
}

pub(crate) fn detach_for_content<R: Runtime>(app: &AppHandle<R>, content_label: &str) {
    let overlay = {
        let state = app.state::<YouTubeChats>();
        let mut overlays = state.lock();
        overlays.remove(content_label)
    };
    if let Some(overlay) = overlay {
        if let Some(window) = app.get_window(&overlay.window) {
            let _ = window.close();
        }
    }
}

/// Reposition every overlay after the workspace window moves or resizes.
pub(crate) fn reposition_for_window<R: Runtime>(app: &AppHandle<R>, window_label: &str) {
    let Some(parent) = app.get_window(window_label) else {
        return;
    };
    let overlays: Vec<(String, PanelRect)> = {
        let state = app.state::<YouTubeChats>();
        let state = state.lock();
        state
            .values()
            .filter(|overlay| overlay.parent == window_label)
            .map(|overlay| (overlay.window.clone(), overlay.rect))
            .collect()
    };
    for (label, rect) in overlays {
        if let Some(window) = app.get_window(&label) {
            let (position, size) = overlay_geometry(&parent, rect);
            let _ = window.set_position(position);
            let _ = window.set_size(size);
        }
    }
}

/// Show the overlay for the window's current tab, if it has one. Used when the
/// workspace window regains focus after being minimized or covered.
pub(crate) fn show_active_for_window<R: Runtime>(app: &AppHandle<R>, window_label: &str) {
    let Some(manager) = app.try_state::<crate::tabs::Tabs>() else {
        return;
    };
    let Some(active) = manager.active_webview(window_label) else {
        return;
    };
    set_active_content(app, window_label, &active);
}

/// Show the overlay that belongs to the active tab and hide the rest.
pub(crate) fn set_active_content<R: Runtime>(
    app: &AppHandle<R>,
    window_label: &str,
    content_label: &str,
) {
    let Some(parent) = app.get_window(window_label) else {
        return;
    };
    let overlays: Vec<(String, PanelRect, bool)> = {
        let state = app.state::<YouTubeChats>();
        let state = state.lock();
        state
            .iter()
            .filter(|(_, overlay)| overlay.parent == window_label)
            .map(|(key, overlay)| (overlay.window.clone(), overlay.rect, key == content_label))
            .collect()
    };
    for (label, rect, active) in overlays {
        if let Some(window) = app.get_window(&label) {
            if active {
                let (position, size) = overlay_geometry(&parent, rect);
                let _ = window.set_position(position);
                let _ = window.set_size(size);
                if !window.is_visible().unwrap_or(false) {
                    let _ = window.show();
                }
            } else {
                let _ = window.hide();
            }
        }
    }
}

pub(crate) fn close_for_window<R: Runtime>(app: &AppHandle<R>, window_label: &str) {
    let labels: Vec<String> = {
        let state = app.state::<YouTubeChats>();
        let mut overlays = state.lock();
        let labels: Vec<String> = overlays
            .values()
            .filter(|overlay| overlay.parent == window_label)
            .map(|overlay| overlay.window.clone())
            .collect();
        overlays.retain(|_, overlay| overlay.parent != window_label);
        labels
    };
    for label in labels {
        if let Some(window) = app.get_window(&label) {
            let _ = window.close();
        }
    }
}

fn overlay_window_label(content_label: &str) -> String {
    format!("{OVERLAY_PREFIX}-win-{content_label}")
}

fn overlay_webview_label(content_label: &str) -> String {
    format!("{OVERLAY_PREFIX}-view-{content_label}")
}

fn overlay_geometry<R: Runtime>(
    parent: &Window<R>,
    rect: PanelRect,
) -> (LogicalPosition<f64>, LogicalSize<f64>) {
    let scale = parent.scale_factor().unwrap_or(1.0);
    let inner = parent
        .inner_position()
        .unwrap_or(PhysicalPosition::new(0, 0))
        .to_logical::<f64>(scale);
    (
        LogicalPosition::new(inner.x + rect.x, inner.y + TAB_BAR_HEIGHT + rect.y),
        LogicalSize::new(rect.width, rect.height),
    )
}

fn popout_url(video_id: &str) -> Result<tauri::Url, String> {
    let mut url: tauri::Url = "https://www.youtube.com/live_chat"
        .parse()
        .map_err(|_| "invalid YouTube chat URL".to_string())?;
    {
        let mut query = url.query_pairs_mut();
        query.append_pair("is_popout", "1");
        query.append_pair("dark_theme", "1");
        query.append_pair("v", video_id);
    }
    Ok(url)
}

fn valid_video_id(video_id: &str) -> bool {
    !video_id.is_empty()
        && video_id.len() <= MAX_VIDEO_ID
        && video_id
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
}

fn allow_navigation<R: Runtime>(app: &AppHandle<R>, target: &tauri::Url) -> bool {
    // Internal frames and data URLs are part of the page, not top-level
    // navigation, so never block them.
    if matches!(target.scheme(), "about" | "data" | "blob") {
        return true;
    }
    if target.scheme() == "https" && is_youtube_or_google(target) {
        return true;
    }
    if matches!(target.scheme(), "http" | "https" | "mailto") {
        crate::open_external_url(app, target);
    }
    false
}

fn is_login_host(target: &tauri::Url) -> bool {
    matches!(
        target.host_str(),
        Some("accounts.google.com") | Some("accounts.youtube.com") | Some("consent.youtube.com")
    )
}

fn is_youtube_or_google(target: &tauri::Url) -> bool {
    let Some(host) = target.host_str() else {
        return false;
    };
    host == "youtube.com"
        || host.ends_with(".youtube.com")
        || host == "youtube-nocookie.com"
        || host.ends_with(".youtube-nocookie.com")
        || host == "google.com"
        || host.ends_with(".google.com")
        || host.ends_with(".googleusercontent.com")
        || host.ends_with(".gstatic.com")
        || host.ends_with(".ggpht.com")
        || host.ends_with(".ytimg.com")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn popout_url_keeps_video_id_in_a_query_pair() {
        let url = popout_url("abc-_123XYZ").expect("valid URL");
        let pairs: HashMap<String, String> = url.query_pairs().into_owned().collect();
        assert_eq!(pairs.get("v").map(String::as_str), Some("abc-_123XYZ"));
        assert_eq!(pairs.get("is_popout").map(String::as_str), Some("1"));
        assert_eq!(pairs.get("dark_theme").map(String::as_str), Some("1"));
        assert_eq!(url.host_str(), Some("www.youtube.com"));
    }

    #[test]
    fn video_id_rejects_query_injection_and_empty_values() {
        assert!(valid_video_id("dQw4w9WgXcQ"));
        assert!(valid_video_id("abc-_123XYZ"));
        assert!(!valid_video_id(""));
        assert!(!valid_video_id("abc&is_popout=0"));
        assert!(!valid_video_id("abc def"));
        assert!(!valid_video_id(&"a".repeat(MAX_VIDEO_ID + 1)));
    }

    #[test]
    fn panel_rect_clamps_invalid_and_negative_values() {
        let rect = PanelRect::new(f64::NAN, -20.0, f64::INFINITY, -1.0);
        assert_eq!(rect.x, 0.0);
        assert_eq!(rect.y, 0.0);
        assert_eq!(rect.width, 1.0);
        assert_eq!(rect.height, 1.0);
    }

    #[test]
    fn youtube_and_google_hosts_are_allowed_by_the_login_window() {
        for value in [
            "https://www.youtube.com/live_chat?v=abc",
            "https://accounts.google.com/ServiceLogin",
            "https://consent.youtube.com/m?continue=https://www.youtube.com/",
            "https://www.gstatic.com/images/branding/googlelogo/1x/logo.png",
        ] {
            let url: tauri::Url = value.parse().unwrap();
            assert!(is_youtube_or_google(&url), "{value}");
        }
    }

    #[test]
    fn unrelated_hosts_open_outside_the_login_window() {
        for value in [
            "https://example.com/",
            "https://google.evil.example/",
            "https://notyoutube.com/",
        ] {
            let url: tauri::Url = value.parse().unwrap();
            assert!(!is_youtube_or_google(&url), "{value}");
        }
    }
}
