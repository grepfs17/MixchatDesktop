use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use crate::server::ServerState;
use serde_json::{json, Value};
use tauri::webview::NewWindowResponse;
use tauri::WebviewWindow;
use tauri::{AppHandle, Manager, Runtime, WebviewUrl, WebviewWindowBuilder};

/// The popup chat only needs a normal desktop browser. WebKitGTK's default UA
/// is flagged by Google sign-in more often than a Chrome UA.
const CHROME_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/125.0.0.0 Safari/537.36";

const WINDOW_LABEL: &str = "youtube-bridge";
const LOGIN_LABEL: &str = "youtube-login";

fn bridge_origin(raw: &str) -> Result<String, String> {
    let url = tauri::Url::parse(raw).map_err(|_| "invalid bridge URL")?;
    let host = url.host_str().ok_or("missing bridge host")?;
    if url.scheme() != "https"
        && !(url.scheme() == "http"
            && crate::config::is_loopback_host(host.trim_matches(['[', ']'])))
    {
        return Err("bridge requires HTTPS outside loopback".into());
    }
    Ok(url.origin().ascii_serialization())
}

/// Google sign-in and its YouTube account handoff pages. These stay in a
/// separate window so the chat page survives as the opener and can finish the
/// YouTube session afterwards.
fn is_login_host(url: &tauri::Url) -> bool {
    let host = url.host_str().unwrap_or("");
    host == "accounts.youtube.com"
        || host == "consent.youtube.com"
        || host == "google.com"
        || host.ends_with(".google.com")
}

fn is_youtube_host(url: &tauri::Url) -> bool {
    let host = url.host_str().unwrap_or("");
    (host == "youtube.com"
        || host == "www.youtube.com"
        || host == "m.youtube.com"
        || host.ends_with(".youtube.com")
        || host == "youtu.be")
        && !is_login_host(url)
}

#[tauri::command]
pub async fn open_youtube_bridge<R: Runtime>(
    app: AppHandle<R>,
    video_id: String,
) -> Result<(), String> {
    let video_id = video_id.trim().to_string();
    if video_id.is_empty()
        || !video_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err("invalid YouTube video id".to_string());
    }
    let state = app.state::<Arc<ServerState>>();
    let origin = bridge_origin(state.url())?;
    let token = state
        .bridge_token()
        .ok_or("Set MIXCHAT_BRIDGE_TOKEN for the desktop and sidecar")?
        .to_owned();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(8))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| e.to_string())?;
    tauri::async_runtime::spawn_blocking(move || open_window(app, client, origin, token, video_id))
        .await
        .map_err(|e| e.to_string())?
}

fn open_window<R: Runtime>(
    app: AppHandle<R>,
    client: reqwest::Client,
    origin: String,
    token: String,
    video_id: String,
) -> Result<(), String> {
    let url = tauri::Url::parse(&format!(
        "https://www.youtube.com/live_chat?is_popout=1&dark_theme=1&v={video_id}"
    ))
    .map_err(|e| e.to_string())?;
    if let Some(window) = app.get_webview_window(WINDOW_LABEL) {
        window.navigate(url).map_err(|e| e.to_string())?;
        window
            .unminimize()
            .and_then(|_| window.show())
            .and_then(|_| window.set_focus())
            .map_err(|e| e.to_string())?;
        return Ok(());
    }
    let navigation_app = app.clone();
    let popup_app = app.clone();
    let alive = Arc::new(AtomicBool::new(true));
    let nav_alive = alive.clone();
    let popup_alive = alive.clone();
    let window = WebviewWindowBuilder::new(&app, WINDOW_LABEL, WebviewUrl::External(url))
        .title("Mixchat YouTube chat")
        .theme(Some(tauri::Theme::Dark))
        .inner_size(430.0, 700.0)
        .min_inner_size(340.0, 480.0)
        .user_agent(CHROME_UA)
        .initialization_script(include_str!("youtube_bridge.js"))
        .on_navigation(move |target| {
            if !matches!(target.scheme(), "https" | "http") {
                return false;
            }
            if is_login_host(target) {
                request_login(&navigation_app, target.clone(), nav_alive.clone());
            } else if is_youtube_host(target) {
                return true;
            } else {
                crate::open_external_url(&navigation_app, target);
            }
            false
        })
        .on_new_window(move |target, _| {
            if is_login_host(&target) {
                request_login(&popup_app, target, popup_alive.clone());
            } else {
                crate::open_external_url(&popup_app, &target);
            }
            NewWindowResponse::Deny
        })
        .build()
        .map_err(|e| e.to_string())?;
    let live = alive.clone();
    window.on_window_event(move |event| {
        if matches!(event, tauri::WindowEvent::Destroyed) {
            live.store(false, Ordering::Release);
        }
    });
    start_command_poll(
        window.clone(),
        alive.clone(),
        client.clone(),
        origin.clone(),
        token.clone(),
    );
    tauri::async_runtime::spawn(async move {
        const MAX_EVENT_ATTEMPTS: u32 = 5;
        const MAX_PENDING_EVENTS: usize = 500;
        let mut pending: Vec<(Value, u32)> = Vec::new();
        while alive.load(Ordering::Acquire) {
            if let Some(events) = page(&window, "b.drain()")
                .await
                .and_then(|v| v.as_array().cloned())
            {
                pending.extend(events.into_iter().map(|event| (event, 0)));
            }
            if pending.len() > MAX_PENDING_EVENTS {
                let dropped = pending.len() - MAX_PENDING_EVENTS;
                pending.drain(0..dropped);
                eprintln!("[youtube-bridge] dropped {dropped} undeliverable chat event(s)");
            }
            let mut retry = Vec::new();
            for (mut event, attempts) in pending.drain(..) {
                let path = match event["kind"].as_str() {
                    Some("hello") => "hello",
                    Some("messages") => "messages",
                    _ => continue,
                };
                event["token"] = json!(token.as_str());
                let delivered = client
                    .post(format!("{origin}/api/youtube-bridge/{path}"))
                    .json(&event)
                    .send()
                    .await
                    .is_ok_and(|response| response.status().is_success());
                if delivered {
                    continue;
                }
                let next = attempts + 1;
                if next >= MAX_EVENT_ATTEMPTS {
                    eprintln!(
                        "[youtube-bridge] failed to deliver {path} event after {next} attempts"
                    );
                } else {
                    retry.push((event, next));
                }
            }
            pending = retry;
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    });
    Ok(())
}

fn page_script(expression: &str) -> String {
    format!("(()=>{{if(window!==top || location.origin!=='https://www.youtube.com' || location.pathname!=='/live_chat')return null;const b=window.__MIXCHAT_BRIDGE_ACTION__;return b ? {expression} : null}})()")
}

async fn page<R: Runtime>(window: &WebviewWindow<R>, expression: &str) -> Option<Value> {
    let script = page_script(expression);
    let (tx, rx) = tokio::sync::oneshot::channel();
    let tx = std::sync::Mutex::new(Some(tx));
    window
        .eval_with_callback(script, move |raw| {
            if let Some(tx) = tx.lock().unwrap().take() {
                let _ = tx.send(raw);
            }
        })
        .ok()?;
    let raw = tokio::time::timeout(Duration::from_secs(2), rx)
        .await
        .ok()?
        .ok()?;
    serde_json::from_str(&raw).ok()
}

fn start_command_poll<R: Runtime>(
    window: WebviewWindow<R>,
    alive: Arc<AtomicBool>,
    client: reqwest::Client,
    origin: String,
    token: String,
) {
    tauri::async_runtime::spawn(async move {
        while alive.load(Ordering::Acquire) {
            tokio::time::sleep(Duration::from_secs(1)).await;
            let Some(session) = page(&window, "b.session()").await else {
                continue;
            };
            let Some(video) = session["video"].as_str() else {
                continue;
            };
            if !alive.load(Ordering::Acquire) {
                break;
            }
            // Dequeued commands share the sidecar waiter's eight-second window.
            let expires = chrono::Utc::now().timestamp_millis() + 6500;
            let Ok(response) = client
                .get(format!("{origin}/api/youtube-bridge/commands"))
                .query(&[("videoId", video)])
                .header("x-mixchat-bridge-token", token.as_str())
                .send()
                .await
            else {
                continue;
            };
            if !response.status().is_success() {
                continue;
            }
            let Ok(data) = response.json::<Value>().await else {
                continue;
            };
            let Some(commands) = data["commands"].as_array() else {
                continue;
            };
            for cmd in commands {
                let result = run_action(&window, &alive, &session, cmd, expires).await;
                let body = json!({"token": token, "videoId": video, "commandId": cmd["id"], "result": result});
                let state = window.state::<Arc<ServerState>>().inner().clone();
                let client = client.clone();
                let endpoint = format!("{origin}/api/youtube-bridge/result");
                tauri::async_runtime::spawn(async move {
                    if deliver_result(&client, &endpoint, &body).await {
                        return;
                    }
                    state.log_error(format!(
                        "YouTube bridge result delivery failed for video {} command {}: {}",
                        body["videoId"], body["commandId"], body["result"]
                    ));
                });
            }
        }
    });
}

async fn deliver_result(client: &reqwest::Client, endpoint: &str, body: &Value) -> bool {
    for delay in [0, 250, 1000] {
        tokio::time::sleep(Duration::from_millis(delay)).await;
        if client
            .post(endpoint)
            .json(body)
            .send()
            .await
            .is_ok_and(|r| r.status().is_success())
        {
            return true;
        }
    }
    false
}

async fn run_action<R: Runtime>(
    window: &WebviewWindow<R>,
    alive: &AtomicBool,
    session: &Value,
    cmd: &Value,
    expires: i64,
) -> Value {
    if chrono::Utc::now().timestamp_millis() >= expires {
        return json!({"ok": false, "error": "Command expired before dispatch"});
    }
    let mut expr = format!("b.start({session},{cmd},{expires})");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
    while alive.load(Ordering::Acquire) && tokio::time::Instant::now() < deadline {
        match page(window, &expr).await {
            Some(result @ Value::Object(_)) if result["ok"].is_boolean() => return result,
            None | Some(Value::Bool(true)) => (),
            _ => break,
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        expr = format!("b.step({session},{})", cmd["id"]);
    }
    json!({"ok":false,"indeterminate":true,"error":"Chat closed, changed or stopped responding. Check YouTube before retrying"})
}

fn request_login<R: Runtime>(app: &AppHandle<R>, target: tauri::Url, alive: Arc<AtomicBool>) {
    let Some(bridge) = app.get_webview_window(WINDOW_LABEL) else {
        return;
    };
    // Snapshot the requesting document before opening the sign-in flow.
    let app = app.clone();
    let requester = bridge.clone();
    let _ = bridge.eval_with_callback(page_script("b.session()"), move |raw| {
        if let Ok(session @ Value::Object(_)) = serde_json::from_str(&raw) {
            if alive.load(Ordering::Acquire) {
                open_login_window(&app, target.clone(), requester.clone(), session);
            }
        }
    });
}

fn open_login_window<R: Runtime>(
    app: &AppHandle<R>,
    target: tauri::Url,
    bridge: WebviewWindow<R>,
    session: Value,
) {
    let Some(generation) = session["generation"]
        .as_str()
        .and_then(|s| uuid::Uuid::parse_str(s).ok())
    else {
        return;
    };
    let label = format!("{LOGIN_LABEL}-{generation}");
    if let Some(login) = app.get_webview_window(&label) {
        let _ = login.navigate(target);
        let _ = login.unminimize();
        let _ = login.show();
        let _ = login.set_focus();
        return;
    }
    let app = app.clone();
    let handed_back = Arc::new(AtomicBool::new(false));
    let nav_app = app.clone();
    let popup_app = app.clone();
    let close_label = label.clone();
    let popup_label = label.clone();
    std::thread::spawn(move || {
        let window = match WebviewWindowBuilder::new(&app, label, WebviewUrl::External(target))
            .title("YouTube sign in")
            .theme(Some(tauri::Theme::Dark))
            .inner_size(520.0, 760.0)
            .min_inner_size(380.0, 520.0)
            .user_agent(CHROME_UA)
            .on_navigation(move |target| {
                let scheme = target.scheme();
                if scheme != "http" && scheme != "https" {
                    return false;
                }
                if is_youtube_host(target) {
                    if !handed_back.swap(true, Ordering::Relaxed) {
                        let app = nav_app.clone();
                        let bridge = bridge.clone();
                        let session = session.clone();
                        let close_label = close_label.clone();
                        // Let the YouTube page set its own session cookies before
                        // returning to the chat.
                        std::thread::spawn(move || {
                            std::thread::sleep(Duration::from_millis(2500));
                            let _ = bridge.eval(page_script(&format!("b.handback({session})")));
                            if let Some(login) = app.get_webview_window(&close_label) {
                                let _ = login.close();
                            }
                        });
                    }
                    return true;
                }
                if is_login_host(target) {
                    return true;
                }
                crate::open_external_url(&nav_app, target);
                false
            })
            .on_new_window(move |target, _features| {
                if is_login_host(&target) || is_youtube_host(&target) {
                    if let Some(window) = popup_app.get_webview_window(&popup_label) {
                        let _ = window.navigate(target);
                    }
                } else {
                    crate::open_external_url(&popup_app, &target);
                }
                NewWindowResponse::Deny
            })
            .build()
        {
            Ok(window) => window,
            Err(error) => {
                eprintln!("[youtube-bridge] failed to open login window: {error}");
                return;
            }
        };
        let _ = window.set_theme(Some(tauri::Theme::Dark));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn retries_the_same_result_after_failed_delivery() {
        use std::io::{BufRead, BufReader, Read, Write};
        use std::net::TcpListener;

        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}/result", server.local_addr().unwrap());
        let body = json!({"videoId":"v","commandId":"c","result":{"ok":true}});
        let expected = body.clone();
        let (done, completed) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for status in ["503 Unavailable", "200 OK"] {
                let (mut stream, _) = server.accept().unwrap();
                let mut reader = BufReader::new(&stream);
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    assert_ne!(reader.read_line(&mut line).unwrap(), 0);
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = n.trim().parse().unwrap();
                    }
                }
                let mut received = vec![0; length];
                reader.read_exact(&mut received).unwrap();
                assert_eq!(
                    serde_json::from_slice::<Value>(&received).unwrap(),
                    expected
                );
                write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                )
                .unwrap();
            }
            done.send(()).unwrap();
        });
        crate::downloads::init_tls();
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(2))
            .build()
            .unwrap();
        assert!(deliver_result(&client, &endpoint, &body).await);
        completed.recv_timeout(Duration::from_secs(2)).unwrap();
    }

    #[test]
    fn credentials_require_tls_or_loopback() {
        for url in [
            "http://localhost:4812/",
            "http://127.0.0.2:4812",
            "http://[::1]:4812",
            "https://sidecar.example",
        ] {
            assert!(bridge_origin(url).is_ok());
        }
        for url in [
            "http://localhost.example",
            "http://localhost@remote.example",
            "ftp://127.0.0.1",
            "bad url",
        ] {
            assert!(bridge_origin(url).is_err());
        }
    }
}
