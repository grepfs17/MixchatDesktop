use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tauri::webview::NewWindowResponse;
use tauri::{AppHandle, Manager, Runtime, WebviewUrl, WebviewWindowBuilder};

/// The popup chat only needs a normal desktop browser. WebKitGTK's default UA
/// is flagged by Google sign-in more often than a Chrome UA.
const CHROME_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/125.0.0.0 Safari/537.36";

const WINDOW_LABEL: &str = "youtube-bridge";
const LOGIN_LABEL: &str = "youtube-login";

/// Shared secret between the injected page script and the local bridge
/// endpoints. Override it with `MIXCHAT_BRIDGE_TOKEN` in packaged builds.
fn bridge_token() -> String {
    std::env::var("MIXCHAT_BRIDGE_TOKEN").unwrap_or_else(|_| "mixchat-dev-bridge".to_string())
}

fn bridge_origin() -> String {
    if let Ok(url) = std::env::var("MIXCHAT_URL") {
        if !url.trim().is_empty() {
            return url.trim_end_matches('/').to_string();
        }
    }
    let port = std::env::var("MIXCHAT_PORT").unwrap_or_else(|_| "3000".to_string());
    format!("http://localhost:{port}")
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
pub fn open_youtube_bridge<R: Runtime>(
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
    open_window(&app, &bridge_origin(), &bridge_token(), &video_id)
}

fn open_window<R: Runtime>(
    app: &AppHandle<R>,
    origin: &str,
    token: &str,
    video_id: &str,
) -> Result<(), String> {
    let url = tauri::Url::parse(&format!(
        "https://www.youtube.com/live_chat?is_popout=1&dark_theme=1&v={video_id}"
    ))
    .map_err(|error| error.to_string())?;

    if let Some(window) = app.get_webview_window(WINDOW_LABEL) {
        let _ = window.navigate(url);
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
        return Ok(());
    }

    let app = app.clone();
    let origin = origin.to_string();
    let token = token.to_string();
    let video_id = video_id.to_string();
    let nav_bridge_url = url.clone();
    let popup_bridge_url = url.clone();
    let nav_origin = origin.clone();
    std::thread::spawn(move || {
        let navigation_app = app.clone();
        let popup_app = app.clone();
        let navigation_origin = nav_origin;
        let script = bridge_script(&origin, &token, &video_id);
        let window = match WebviewWindowBuilder::new(
            &app,
            WINDOW_LABEL,
            WebviewUrl::External(url),
        )
        .title("Mixchat YouTube chat")
        .theme(Some(tauri::Theme::Dark))
        .inner_size(430.0, 700.0)
        .min_inner_size(340.0, 480.0)
        .user_agent(CHROME_UA)
        .initialization_script(script)
        .on_navigation(move |target| {
            let scheme = target.scheme();
            if scheme == "mixchat-bridge" {
                if target.host_str() == Some("result") {
                    if let Some((_, payload)) = target
                        .query_pairs()
                        .find(|(key, _)| key == "payload")
                    {
                        let origin = navigation_origin.clone();
                        let payload = payload.to_string();
                        tauri::async_runtime::spawn(async move {
                            let client = reqwest::Client::new();
                            let _ = client
                                .post(format!("{origin}/api/youtube-bridge/result"))
                                .header("Content-Type", "application/json")
                                .body(payload)
                                .send()
                                .await;
                        });
                    }
                }
                return false;
            }
            if scheme != "http" && scheme != "https" {
                return false;
            }
            if is_login_host(target) {
                open_login_window(&navigation_app, target.clone(), nav_bridge_url.clone());
                return false;
            }
            if is_youtube_host(target) {
                return true;
            }
            crate::open_external_url(&navigation_app, target);
            false
        })
        .on_new_window(move |target, _features| {
            if is_login_host(&target) {
                open_login_window(&popup_app, target, popup_bridge_url.clone());
            } else {
                crate::open_external_url(&popup_app, &target);
            }
            NewWindowResponse::Deny
        })
        .build()
        {
            Ok(window) => window,
            Err(error) => {
                eprintln!("[youtube-bridge] failed to open window: {error}");
                return;
            }
        };
        let _ = window.set_theme(Some(tauri::Theme::Dark));
        start_command_poll(app.clone(), origin.clone(), token.clone(), video_id.clone());
    });

    Ok(())
}

/// Delivers queued bridge commands from the shell, not from a page timer.
/// WebKitGTK throttles background page timers, which silently disabled the
/// injected poll. The shell loop only needs the page context to run the DOM
/// action.
fn start_command_poll<R: Runtime>(
    app: AppHandle<R>,
    origin: String,
    token: String,
    initial_video: String,
) {
    tauri::async_runtime::spawn(async move {
        let client = reqwest::Client::new();
        loop {
            tokio::time::sleep(Duration::from_millis(1000)).await;
            let Some(window) = app.get_webview_window(WINDOW_LABEL) else {
                break;
            };
            let video_id = window
                .url()
                .ok()
                .and_then(|url| {
                    url.query_pairs()
                        .find(|(key, _)| key == "v")
                        .map(|(_, value)| value.to_string())
                })
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| initial_video.clone());
            let mut endpoint =
                match tauri::Url::parse(&format!("{origin}/api/youtube-bridge/commands")) {
                    Ok(url) => url,
                    Err(_) => continue,
                };
            endpoint
                .query_pairs_mut()
                .append_pair("videoId", &video_id)
                .append_pair("token", &token);
            let Ok(response) = client.get(endpoint).send().await else {
                continue;
            };
            let Ok(data) = response.json::<serde_json::Value>().await else {
                continue;
            };
            let Some(commands) = data.get("commands").and_then(|value| value.as_array()) else {
                continue;
            };
            for command in commands {
                let Some(window) = app.get_webview_window(WINDOW_LABEL) else {
                    break;
                };
                let json = serde_json::to_string(command).unwrap_or_default();
                if command.get("type").and_then(|value| value.as_str())
                    == Some("timeoutUser")
                {
                    let open = format!(
                        "window.__MIXCHAT_BRIDGE_ACTION__ && window.__MIXCHAT_BRIDGE_ACTION__.openTimeout({json});"
                    );
                    let _ = window.eval(open);
                    // The duration popup renders after the Timeout click. Time
                    // it on the shell clock, not the throttled page timer.
                    tokio::time::sleep(Duration::from_millis(1500)).await;
                    let seconds = command
                        .get("seconds")
                        .and_then(|value| value.as_i64())
                        .unwrap_or(0);
                    let id = command
                        .get("id")
                        .and_then(|value| value.as_str())
                        .unwrap_or("");
                    let id_json = serde_json::to_string(id).unwrap_or_default();
                    let select = format!(
                        "window.__MIXCHAT_BRIDGE_ACTION__ && window.__MIXCHAT_BRIDGE_ACTION__.selectTimeout({seconds}, {id_json});"
                    );
                    if let Some(window) = app.get_webview_window(WINDOW_LABEL) {
                        let _ = window.eval(select);
                    }
                    // Let the selected duration settle, then confirm the
                    // dialog YouTube shows before verifying the result.
                    tokio::time::sleep(Duration::from_millis(1000)).await;
                    let confirm = format!(
                        "window.__MIXCHAT_BRIDGE_ACTION__ && window.__MIXCHAT_BRIDGE_ACTION__.confirmTimeout({id_json});"
                    );
                    if let Some(window) = app.get_webview_window(WINDOW_LABEL) {
                        let _ = window.eval(confirm);
                    }
                    tokio::time::sleep(Duration::from_millis(1000)).await;
                    let verify = format!(
                        "window.__MIXCHAT_BRIDGE_ACTION__ && window.__MIXCHAT_BRIDGE_ACTION__.verifyTimeout({id_json}, {seconds});"
                    );
                    if let Some(window) = app.get_webview_window(WINDOW_LABEL) {
                        let _ = window.eval(verify);
                    }
                } else {
                    let js = format!(
                        "window.__MIXCHAT_BRIDGE_ACTION__ && window.__MIXCHAT_BRIDGE_ACTION__.run({json});"
                    );
                    let _ = window.eval(js);
                }
            }
        }
    });
}

fn open_login_window<R: Runtime>(
    app: &AppHandle<R>,
    target: tauri::Url,
    chat_url: tauri::Url,
) {
    if let Some(window) = app.get_webview_window(LOGIN_LABEL) {
        let _ = window.navigate(target);
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
        return;
    }

    let app = app.clone();
    let handed_back = Arc::new(AtomicBool::new(false));
    let nav_app = app.clone();
    let popup_app = app.clone();
    let bridge_url = chat_url;
    std::thread::spawn(move || {
        let window = match WebviewWindowBuilder::new(
            &app,
            LOGIN_LABEL,
            WebviewUrl::External(target),
        )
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
                    let bridge_url = bridge_url.clone();
                    // Let the YouTube page set its own session cookies before
                    // returning to the chat.
                    std::thread::spawn(move || {
                        std::thread::sleep(Duration::from_millis(2500));
                        if let Some(bridge) = app.get_webview_window(WINDOW_LABEL) {
                            let _ = bridge.navigate(bridge_url);
                            let _ = bridge.unminimize();
                            let _ = bridge.show();
                            let _ = bridge.set_focus();
                        }
                        if let Some(login) = app.get_webview_window(LOGIN_LABEL) {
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
            if let Some(window) = popup_app.get_webview_window(LOGIN_LABEL) {
                let _ = window.navigate(target);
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

fn bridge_script(origin: &str, token: &str, video_id: &str) -> String {
    let config = serde_json::json!({
        "origin": origin,
        "token": token,
        "videoId": video_id,
    });
    format!("window.__MIXCHAT_BRIDGE__ = {config};\n{BRIDGE_JS}")
}

/// Reads the page's own InnerTube traffic and performs UI actions on request.
/// It never sends cookies anywhere: the page keeps its own session and the
/// bridge only forwards chat JSON and clicks the official menu.
const BRIDGE_JS: &str = r##"
(function () {
  var cfg = window.__MIXCHAT_BRIDGE__;
  if (!cfg) return;
  var origFetch = window.fetch.bind(window);

  function currentVideoId() {
    try {
      return new URL(location.href).searchParams.get("v") || cfg.videoId;
    } catch (e) {
      return cfg.videoId;
    }
  }

  function post(path, body) {
    try {
      return origFetch(cfg.origin + path, {
        method: "POST",
        mode: "no-cors",
        credentials: "omit",
        headers: { "Content-Type": "text/plain" },
        body: JSON.stringify(Object.assign({
          token: cfg.token,
          videoId: currentVideoId(),
          href: location.href
        }, body))
      }).catch(function () {});
    } catch (e) {
      return Promise.resolve();
    }
  }

  window.fetch = function (input, init) {
    var url = typeof input === "string" ? input : (input && input.url) || "";
    var promise = origFetch(input, init);
    if (url.indexOf("/youtubei/v1/live_chat/get_live_chat") !== -1 &&
        url.indexOf("get_live_chat_replay") === -1) {
      promise.then(function (res) {
        try {
          res.clone().json().then(function (data) {
            post("/api/youtube-bridge/messages", { response: data });
          }).catch(function () {});
        } catch (e) {}
      }).catch(function () {});
    }
    return promise;
  };

  function deepAll(selector, root, out) {
    root = root || document;
    out = out || [];
    try {
      out.push.apply(out, root.querySelectorAll(selector));
    } catch (e) {}
    var all = root.querySelectorAll("*");
    for (var i = 0; i < all.length; i++) {
      var shadow = all[i].shadowRoot;
      if (shadow) deepAll(selector, shadow, out);
    }
    return out;
  }

  function textOf(el) {
    return (el && el.textContent ? el.textContent : "")
      .replace(/\s+/g, " ")
      .trim();
  }

  function normalize(value) {
    return textOf({ textContent: value || "" })
      .replace(/^@/, "")
      .toLowerCase();
  }

  function findRow(author) {
    var rows = deepAll(
      "yt-live-chat-text-message-renderer," +
      "yt-live-chat-paid-message-renderer," +
      "yt-live-chat-membership-item-renderer," +
      "yt-live-chat-paid-sticker-renderer"
    );
    var wanted = normalize(author);
    for (var i = rows.length - 1; i >= 0; i--) {
      var row = rows[i];
      var nameEl =
        (row.shadowRoot && row.shadowRoot.querySelector("#author-name")) ||
        row.querySelector("#author-name");
      if (normalize(textOf(nameEl)) === wanted) return row;
    }
    return null;
  }

  function openRowMenu(row) {
    var button =
      (row.shadowRoot &&
        (row.shadowRoot.querySelector("#menu") ||
          row.shadowRoot.querySelector("#menu-button"))) ||
      row.querySelector("#menu") ||
      row.querySelector("#menu-button");
    if (!button) return false;
    button.click();
    return true;
  }

  function sleep(ms) {
    return new Promise(function (resolve) {
      setTimeout(resolve, ms);
    });
  }

  function menuItems() {
    return deepAll("ytd-menu-service-item-renderer,tp-yt-paper-item");
  }

  function menuLabels(items) {
    var out = [];
    for (var i = 0; i < items.length; i++) {
      var value = textOf(items[i]);
      if (value) out.push(value);
    }
    return out;
  }

  function dispatchClick(el) {
    try {
      el.dispatchEvent(
        new MouseEvent("mousedown", {
          bubbles: true,
          composed: true,
          cancelable: true,
          view: window
        })
      );
      el.dispatchEvent(
        new MouseEvent("mouseup", {
          bubbles: true,
          composed: true,
          cancelable: true,
          view: window
        })
      );
      el.dispatchEvent(
        new MouseEvent("click", {
          bubbles: true,
          composed: true,
          cancelable: true,
          view: window
        })
      );
    } catch (e) {
      try {
        el.click();
      } catch (e2) {}
    }
  }

  function innerTarget(el) {
    var root = el.shadowRoot || el;
    if (root.querySelector) {
      var found = root.querySelector("tp-yt-paper-item, a, button");
      if (found) return found;
    }
    return el;
  }

  function findMenuItem(re) {
    var items = menuItems();
    for (var i = 0; i < items.length; i++) {
      var label = textOf(items[i]);
      if (re.test(label)) return { el: items[i], label: label };
    }
    return null;
  }

  function channelEntry() {
    return findMenuItem(/hide user (on|from) (this )?channel/i);
  }

  function waitForChannelEntry(timeoutMs) {
    return new Promise(function (resolve) {
      var immediate = channelEntry();
      if (immediate) {
        resolve(immediate);
        return;
      }
      var done = false;
      var observer = new MutationObserver(function () {
        var entry = channelEntry();
        if (!entry) return;
        if (done) return;
        done = true;
        try {
          observer.disconnect();
        } catch (e) {}
        resolve(entry);
      });
      try {
        observer.observe(document.documentElement, {
          childList: true,
          subtree: true
        });
      } catch (e) {}
      // The observer does the real work. This is only a safety net.
      setTimeout(function () {
        if (done) return;
        done = true;
        try {
          observer.disconnect();
        } catch (e) {}
        resolve(channelEntry());
      }, timeoutMs);
    });
  }

  function watchForConfirmDialog() {
    var done = false;
    function check() {
      if (done) return;
      var buttons = deepAll(
        "yt-confirm-dialog-renderer tp-yt-paper-button," +
        "yt-confirm-dialog-renderer button," +
        "ytd-confirm-dialog-renderer tp-yt-paper-button," +
        "ytd-confirm-dialog-renderer button," +
        "tp-yt-paper-dialog tp-yt-paper-button"
      );
      for (var i = 0; i < buttons.length; i++) {
        var label = textOf(buttons[i]);
        if (/^(hide|hide user|confirm|yes|ok)$/i.test(label)) {
          dispatchClick(buttons[i]);
          done = true;
          try {
            observer.disconnect();
          } catch (e) {}
          return;
        }
      }
    }
    var observer = new MutationObserver(check);
    try {
      observer.observe(document.documentElement, {
        childList: true,
        subtree: true
      });
    } catch (e) {}
    check();
    setTimeout(function () {
      try {
        observer.disconnect();
      } catch (e) {}
    }, 10000);
  }

  function durationSeconds(label) {
    var m = String(label || "").match(
      /(\d+)\s*(seconds?|secs?|s|minutes?|mins?|m|hours?|hrs?|h|days?|d)\b/i
    );
    if (!m) return null;
    var n = parseInt(m[1], 10);
    var unit = m[2].toLowerCase();
    if (unit.charAt(0) === "s") return n;
    if (unit.charAt(0) === "m") return n * 60;
    if (unit.charAt(0) === "h") return n * 3600;
    return n * 86400;
  }

  function waitForMenuItem(re, timeoutMs) {
    return new Promise(function (resolve) {
      var immediate = findMenuItem(re);
      if (immediate) {
        resolve(immediate);
        return;
      }
      var done = false;
      var observer = new MutationObserver(function () {
        var entry = findMenuItem(re);
        if (!entry || done) return;
        done = true;
        try {
          observer.disconnect();
        } catch (e) {}
        resolve(entry);
      });
      try {
        observer.observe(document.documentElement, {
          childList: true,
          subtree: true
        });
      } catch (e) {}
      setTimeout(function () {
        if (done) return;
        done = true;
        try {
          observer.disconnect();
        } catch (e) {}
        resolve(findMenuItem(re));
      }, timeoutMs);
    });
  }

  function waitForDuration(seconds, timeoutMs) {
    return new Promise(function (resolve) {
      function find() {
        return findDuration(seconds);
      }
      var immediate = find();
      if (immediate) {
        resolve(immediate);
        return;
      }

      // The duration list is a popup rendered after the Timeout click. It can
      // live in a shadow root, so watch the document and every shadow root.
      var done = false;
      var observers = [];
      var attached = new WeakSet();
      function finish(entry) {
        if (done) return;
        done = true;
        for (var i = 0; i < observers.length; i++) {
          try {
            observers[i].disconnect();
          } catch (e) {}
        }
        resolve(entry);
      }
      function scan() {
        var entry = find();
        if (entry) finish(entry);
      }
      function attach(root) {
        if (!root || attached.has(root)) return;
        attached.add(root);
        try {
          var observer = new MutationObserver(function () {
            scan();
            attachNew();
          });
          observer.observe(root, { childList: true, subtree: true });
          observers.push(observer);
        } catch (e) {}
      }
      function attachNew() {
        var all = document.querySelectorAll("*");
        for (var i = 0; i < all.length; i++) {
          if (all[i].shadowRoot) attach(all[i].shadowRoot);
        }
      }
      attach(document.documentElement);
      attachNew();
      scan();
      setTimeout(function () {
        finish(find());
      }, timeoutMs);
    });
  }

  async function hideUser(cmd) {
    var row = findRow(cmd.author);
    if (!row) {
      var rows = deepAll(
        "yt-live-chat-text-message-renderer," +
        "yt-live-chat-paid-message-renderer," +
        "yt-live-chat-membership-item-renderer," +
        "yt-live-chat-paid-sticker-renderer"
      );
      var authors = [];
      for (var i = 0; i < rows.length; i++) {
        var el =
          (rows[i].shadowRoot && rows[i].shadowRoot.querySelector("#author-name")) ||
          rows[i].querySelector("#author-name");
        var name = textOf(el);
        if (name) authors.push(name);
      }
      return {
        ok: false,
        error: "author row not found",
        authors: authors.slice(-15)
      };
    }
    if (!openRowMenu(row)) {
      return { ok: false, error: "menu button not found" };
    }
    var entry = await waitForChannelEntry(4000);
    if (!entry) {
      return {
        ok: false,
        error: "menu did not show the channel entry",
        menu: menuLabels(menuItems()).slice(0, 40)
      };
    }
    dispatchClick(innerTarget(entry.el));
    watchForConfirmDialog();
    return { ok: true, label: entry.label, via: "observer" };
  }

  async function timeoutUser(cmd) {
    var row = findRow(cmd.author);
    if (!row) {
      var rows = deepAll(
        "yt-live-chat-text-message-renderer," +
        "yt-live-chat-paid-message-renderer," +
        "yt-live-chat-membership-item-renderer," +
        "yt-live-chat-paid-sticker-renderer"
      );
      var authors = [];
      for (var i = 0; i < rows.length; i++) {
        var el =
          (rows[i].shadowRoot && rows[i].shadowRoot.querySelector("#author-name")) ||
          rows[i].querySelector("#author-name");
        var name = textOf(el);
        if (name) authors.push(name);
      }
      return {
        ok: false,
        error: "author row not found",
        authors: authors.slice(-15)
      };
    }
    if (!openRowMenu(row)) {
      return { ok: false, error: "menu button not found" };
    }

    var timeoutEntry = await waitForMenuItem(/timeout/i, 2500);
    if (!timeoutEntry) {
      // Some layouts show the durations directly in the first menu.
      var flatEntry = await waitForDuration(cmd.seconds, 1500);
      if (flatEntry) {
        dispatchClick(innerTarget(flatEntry.el));
        return { ok: true, label: flatEntry.label, via: "flat" };
      }
      return {
        ok: false,
        error: "timeout entry not found",
        menu: menuLabels(menuItems()).slice(0, 40)
      };
    }
    dispatchClick(innerTarget(timeoutEntry.el));
    var durationEntry = await waitForDuration(cmd.seconds, 3500);
    if (!durationEntry) {
      return {
        ok: false,
        error: "timeout duration not found",
        menu: menuLabels(menuItems()).slice(0, 40)
      };
    }
    dispatchClick(innerTarget(durationEntry.el));
    return { ok: true, label: durationEntry.label, via: "submenu" };
  }

  function collectAuthors() {
    var rows = deepAll(
      "yt-live-chat-text-message-renderer," +
      "yt-live-chat-paid-message-renderer," +
      "yt-live-chat-membership-item-renderer," +
      "yt-live-chat-paid-sticker-renderer"
    );
    var authors = [];
    for (var i = 0; i < rows.length; i++) {
      var el =
        (rows[i].shadowRoot && rows[i].shadowRoot.querySelector("#author-name")) ||
        rows[i].querySelector("#author-name");
      var name = textOf(el);
      if (name) authors.push(name);
    }
    return authors.slice(-15);
  }

  function isVisible(el) {
    try {
      if (el.offsetParent === null) {
        var style = getComputedStyle(el);
        if (style.position !== "fixed") return false;
      }
      var rect = el.getBoundingClientRect();
      return rect.width > 0 && rect.height > 0;
    } catch (e) {
      return true;
    }
  }

  function isMenuElement(el) {
    var node = el;
    while (node) {
      var tag = String(node.tagName || "").toLowerCase();
      if (
        tag.indexOf("menu") !== -1 ||
        tag.indexOf("dropdown") !== -1 ||
        tag.indexOf("dialog") !== -1 ||
        tag.indexOf("paper-item") !== -1
      ) {
        return true;
      }
      node = node.parentNode || (node.getRootNode && node.getRootNode().host);
    }
    return false;
  }

  function clickableAncestor(el) {
    var node = el;
    while (node) {
      var tag = String(node.tagName || "").toLowerCase();
      if (
        tag === "tp-yt-paper-item" ||
        tag === "ytd-menu-service-item-renderer" ||
        tag === "ytd-menu-navigation-item-renderer" ||
        tag === "ytd-button-renderer" ||
        tag === "tp-yt-paper-button" ||
        tag === "button" ||
        tag === "a"
      ) {
        return node;
      }
      node = node.parentNode || (node.getRootNode && node.getRootNode().host);
    }
    return el;
  }

  function durationLabels() {
    var all = deepAll("*");
    var out = [];
    for (var i = 0; i < all.length; i++) {
      if (!isMenuElement(all[i])) continue;
      var label = textOf(all[i]);
      if (!label || label.length > 60) continue;
      if (durationSeconds(label) !== null) out.push(label);
    }
    return out;
  }

  function findDuration(seconds) {
    var all = deepAll("*");
    var best = null;
    for (var i = 0; i < all.length; i++) {
      var el = all[i];
      if (!isMenuElement(el) || !isVisible(el)) continue;
      var label = textOf(el);
      if (!label || label.length > 60) continue;
      if (durationSeconds(label) !== seconds) continue;
      if (!best || textOf(best.el).length > label.length) {
        best = { el: el, label: label };
      }
    }
    return best;
  }

  function postResult(commandId, result) {
    var payload = {
      token: cfg.token,
      videoId: currentVideoId(),
      commandId: commandId,
      result: result
    };
    try {
      location.href =
        "mixchat-bridge://result?payload=" +
        encodeURIComponent(JSON.stringify(payload));
    } catch (e) {}
  }

  function openTimeout(cmd) {
    var row = findRow(cmd.author);
    if (!row) {
      postResult(cmd.id, {
        ok: false,
        error: "author row not found",
        authors: collectAuthors()
      });
      return;
    }
    if (!openRowMenu(row)) {
      postResult(cmd.id, { ok: false, error: "menu button not found" });
      return;
    }
    waitForMenuItem(/timeout/i, 2500).then(function (entry) {
      if (!entry) {
        postResult(cmd.id, {
          ok: false,
          error: "timeout entry not found",
          menu: menuLabels(menuItems()).slice(0, 40)
        });
        return;
      }
      dispatchClick(innerTarget(entry.el));
    });
  }

  function findConfirmButton() {
    var all = deepAll("*");
    var best = null;
    for (var i = 0; i < all.length; i++) {
      var el = all[i];
      if (!isMenuElement(el) || !isVisible(el)) continue;
      var label = textOf(el);
      if (!label || label.length > 40) continue;
      if (!/^(confirm|timeout|yes|ok)$/i.test(label)) continue;
      if (!best || textOf(best.el).length > label.length) {
        best = { el: el, label: label };
      }
    }
    return best;
  }

  function tagChain(el) {
    var out = [];
    var node = el;
    while (node && out.length < 10) {
      out.push(String(node.tagName || node.nodeName || "?"));
      node = node.parentNode || (node.getRootNode && node.getRootNode().host);
    }
    return out;
  }

  function selectTimeout(seconds, commandId) {
    var entry = findDuration(seconds);
    if (entry) {
      dispatchClick(innerTarget(clickableAncestor(entry.el)));
      window.__MIXCHAT_TIMEOUT_PENDING__ = {
        commandId: commandId,
        seconds: seconds,
        label: entry.label,
        tags: tagChain(entry.el)
      };
      return;
    }
    waitForDuration(seconds, 2500).then(function (found) {
      if (!found) {
        postResult(commandId, {
          ok: false,
          error: "timeout duration not found",
          menu: durationLabels().slice(0, 40)
        });
        return;
      }
      dispatchClick(innerTarget(clickableAncestor(found.el)));
      window.__MIXCHAT_TIMEOUT_PENDING__ = {
        commandId: commandId,
        seconds: seconds,
        label: found.label,
        tags: tagChain(found.el)
      };
    });
  }

  function verifyTimeout(commandId, seconds) {
    var pending = window.__MIXCHAT_TIMEOUT_PENDING__ || {};
    var still = findDuration(seconds);
    var confirm = findConfirmButton();
    if (still || confirm) {
      postResult(commandId, {
        ok: false,
        error: still
          ? "timeout duration click did not apply"
          : "timeout confirmation did not apply",
        tags: (pending.tags || [])
          .concat(still ? tagChain(still.el) : tagChain(confirm.el))
          .slice(0, 16),
        menu: durationLabels().slice(0, 40)
      });
      return;
    }
    postResult(commandId, {
      ok: true,
      label: pending.label || "",
      confirmed: pending.confirmed || null,
      via: "popup"
    });
  }



  function confirmTimeout(commandId) {
    var confirm = findConfirmButton();
    if (!confirm) return;
    dispatchClick(innerTarget(clickableAncestor(confirm.el)));
    var pending = window.__MIXCHAT_TIMEOUT_PENDING__ || {};
    pending.confirmed = confirm.label;
    pending.confirmTags = tagChain(confirm.el);
    window.__MIXCHAT_TIMEOUT_PENDING__ = pending;
  }

  function runCommand(cmd) {
    if (cmd.type === "hideUser") return hideUser(cmd);
    if (cmd.type === "timeoutUser") return timeoutUser(cmd);
    return Promise.resolve({ ok: false, error: "unknown command: " + cmd.type });
  }

  function poll() {
    origFetch(
      cfg.origin +
        "/api/youtube-bridge/commands?videoId=" +
        encodeURIComponent(currentVideoId()) +
        "&token=" +
        encodeURIComponent(cfg.token),
      { cache: "no-store" }
    )
      .then(function (res) {
        return res.ok ? res.json() : null;
      })
      .then(function (data) {
        var commands = (data && data.commands) || [];
        return commands.reduce(function (chain, cmd) {
          return chain.then(function () {
            return runCommand(cmd).then(function (result) {
              return post("/api/youtube-bridge/result", {
                commandId: cmd.id,
                result: result
              });
            });
          });
        }, Promise.resolve());
      })
      .catch(function () {})
      .then(function () {
        setTimeout(poll, 1500);
      });
  }

  window.__MIXCHAT_BRIDGE_ACTION__ = {
    openTimeout: openTimeout,
    selectTimeout: selectTimeout,
    confirmTimeout: confirmTimeout,
    verifyTimeout: verifyTimeout,
    run: function (cmd) {
      post("/api/youtube-bridge/debug", {
        message: "run " + cmd.id + " " + cmd.type
      });
      return Promise.resolve()
        .then(function () {
          return runCommand(cmd);
        })
        .catch(function (err) {
          return {
            ok: false,
            error:
              "bridge action threw: " +
              (err && err.message ? err.message : String(err))
          };
        })
        .then(function (result) {
          postResult(cmd.id, result);
          return undefined;
        });
    }
  };

  post("/api/youtube-bridge/hello", { title: document.title });
})();
"##;
