(() => {
  if (window.__MIXCHAT_SETTINGS__) return;

  const css = `
.mxc-settings-overlay {
  position: fixed;
  inset: 0;
  z-index: 2147483646;
  display: grid;
  place-items: center;
  padding: 16px;
  background: rgba(0, 0, 0, 0.55);
}
.mxc-settings-overlay *,
.mxc-settings-overlay *::before,
.mxc-settings-overlay *::after { box-sizing: border-box; }
.mxc-settings-panel {
  width: min(560px, calc(100vw - 32px));
  max-height: calc(100vh - 32px);
  overflow-y: auto;
  padding: 22px 22px 18px;
  background: var(--color-bg-secondary, #141417);
  border: 1px solid color-mix(in srgb, var(--color-text-primary, #f1f5f9) 10%, transparent);
  border-radius: var(--radius-xl, 0);
  box-shadow: var(--shadow-lg, 0 20px 25px -5px rgba(0, 0, 0, 0.5));
  color: var(--color-text-primary, #f1f5f9);
  font-family: var(--font-ui, "Figtree", -apple-system, BlinkMacSystemFont, "Segoe UI", system-ui, sans-serif);
  font-size: 13px;
  line-height: 1.5;
}
.mxc-settings-title {
  margin: 0;
  font-size: 16px;
  font-weight: 650;
  letter-spacing: -0.01em;
}
.mxc-settings-intro {
  margin: 8px 0 4px;
  color: var(--color-text-secondary, #94a3b8);
}
.mxc-settings-panel a {
  color: var(--color-accent, #9e4073);
  text-decoration: none;
}
.mxc-settings-panel a:hover { text-decoration: underline; }
.mxc-settings-field {
  display: flex;
  flex-direction: column;
  gap: 5px;
  margin-top: 14px;
}
.mxc-settings-label {
  font-weight: 600;
}
.mxc-settings-input {
  width: 100%;
  padding: 8px 10px;
  border: 1px solid var(--color-border-medium, #2a2a32);
  border-radius: var(--radius-md, 0);
  background: var(--color-bg-primary, #0c0c0e);
  color: inherit;
  font: inherit;
  outline: none;
}
.mxc-settings-input:focus {
  border-color: var(--color-accent, #9e4073);
  box-shadow: 0 0 0 2px color-mix(in srgb, var(--color-accent, #9e4073) 28%, transparent);
}
.mxc-settings-input:disabled { opacity: 0.6; }
.mxc-settings-secret-row {
  display: flex;
  gap: 8px;
}
.mxc-settings-secret-row .mxc-settings-input { flex: 1 1 auto; }
.mxc-settings-hint {
  margin: 10px 0 0;
  color: var(--color-text-secondary, #94a3b8);
  font-size: 12px;
}
.mxc-settings-link {
  padding: 0;
  border: 0;
  background: transparent;
  color: var(--color-accent, #9e4073);
  font: inherit;
  text-decoration: underline;
  cursor: pointer;
}
.mxc-settings-link:hover { color: var(--color-text-primary, #f1f5f9); }
.mxc-settings-hint code {
  padding: 1px 5px;
  background: var(--color-bg-hover, #292930);
  border-radius: var(--radius-sm, 0);
  color: var(--color-text-primary, #f1f5f9);
  font-size: 11px;
  word-break: break-all;
}
.mxc-settings-status {
  min-height: 18px;
  margin: 14px 0 0;
  color: var(--color-text-secondary, #94a3b8);
  font-size: 12px;
}
.mxc-settings-status[data-kind="ok"] { color: var(--color-notification-success, #10b981); }
.mxc-settings-status[data-kind="warn"] { color: var(--color-notification-warning, #f59e0b); }
.mxc-settings-status[data-kind="error"] { color: var(--color-notification-error, #ef4444); }
.mxc-settings-actions {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px;
  margin-top: 16px;
  padding-top: 14px;
  border-top: 1px solid var(--color-border-medium, #2a2a32);
}
.mxc-settings-spacer { flex: 1 1 auto; }
.mxc-settings-button {
  padding: 7px 14px;
  border: 1px solid var(--color-border-medium, #2a2a32);
  border-radius: var(--radius-md, 0);
  background: transparent;
  color: inherit;
  font: inherit;
  font-weight: 600;
  cursor: pointer;
}
.mxc-settings-button:hover:not(:disabled) {
  background: var(--color-bg-hover, #292930);
}
.mxc-settings-button:disabled {
  opacity: 0.55;
  cursor: default;
}
.mxc-settings-button[data-variant="primary"] {
  border-color: var(--color-accent, #9e4073);
  background: var(--color-accent, #9e4073);
  color: #fff;
}
.mxc-settings-button[data-variant="primary"]:hover:not(:disabled) {
  background: color-mix(in srgb, var(--color-accent, #9e4073) 84%, #fff);
}
.mxc-settings-button[data-variant="danger"] { color: var(--color-notification-error, #ef4444); }
.mxc-settings-path {
  margin: 12px 0 0;
  color: var(--color-text-secondary, #94a3b8);
  font-size: 11px;
  word-break: break-all;
}
`;

  let overlay = null;
  let panel = null;
  let opener = null;
  let status = null;
  let busy = false;
  let available = true;
  let fields = null;

  function invoke(command, args) {
    const internals = window.__TAURI_INTERNALS__;
    if (!internals || typeof internals.invoke !== "function") {
      return Promise.reject(new Error("The Mixchat desktop bridge is unavailable."));
    }
    return internals.invoke(command, args);
  }

  function el(tag, attributes, ...children) {
    const node = document.createElement(tag);
    for (const [key, value] of Object.entries(attributes || {})) {
      if (key === "className") node.className = value;
      else if (key === "text") node.textContent = value;
      else if (key === "hidden") node.hidden = Boolean(value);
      else if (key.startsWith("on") && typeof value === "function") {
        node.addEventListener(key.slice(2).toLowerCase(), value);
      } else node.setAttribute(key, value);
    }
    for (const child of children) {
      if (child == null) continue;
      node.appendChild(typeof child === "string" ? document.createTextNode(child) : child);
    }
    return node;
  }

  function ensureStyle() {
    if (document.getElementById("mxc-settings-style")) return;
    const style = document.createElement("style");
    style.id = "mxc-settings-style";
    style.textContent = css;
    (document.head || document.documentElement).appendChild(style);
  }

  function setStatus(text, kind) {
    if (!fields || !fields.status) return;
    fields.status.textContent = text || "";
    if (kind) fields.status.dataset.kind = kind;
    else delete fields.status.dataset.kind;
  }

  function setBusy(value) {
    busy = value;
    if (!fields) return;
    const disabled = value || !available;
    for (const input of [fields.clientId, fields.clientSecret]) input.disabled = disabled;
    fields.showSecret.disabled = disabled;
    fields.save.disabled = disabled;
    fields.clear.disabled = disabled;
    fields.close.disabled = value;
  }

  function updateFromStatus(next) {
    status = next;
    available = next.enabled !== false;
    if (!fields) return;
    fields.clientId.value = next.clientId || "";
    fields.clientSecret.value = "";
    fields.clientSecret.placeholder = next.hasClientSecret
      ? "Enter a new secret to replace the saved one"
      : "GOCSPX-...";
    fields.clear.hidden = !next.configured || !available;
    fields.redirect.textContent = next.redirectUri;
    fields.path.textContent = next.path;
  }

  async function waitForServer() {
    const started = Date.now();
    let sawFailure = false;
    const deadline = started + 20_000;
    while (Date.now() < deadline) {
      try {
        const controller = new AbortController();
        const timer = setTimeout(() => controller.abort(), 1500);
        const response = await fetch("/api/parent-domain", {
          cache: "no-store",
          signal: controller.signal,
        });
        clearTimeout(timer);
        if (response.ok) {
          // The old server is killed before the save command returns. Require
          // one failed poll so a stale server cannot make the success message
          // claim credentials that are not active yet.
          if (sawFailure) return true;
        } else {
          sawFailure = true;
        }
      } catch (error) {
        sawFailure = true;
      }
      await new Promise((resolve) => setTimeout(resolve, 500));
    }
    return false;
  }

  async function openHelp() {
    try {
      await invoke("youtube_credentials_help");
    } catch (error) {
      setStatus(String(error || "Could not open the help page."), "error");
    }
  }

  async function save() {
    if (busy || !available) return;
    const clientId = fields.clientId.value.trim();
    const clientSecret = fields.clientSecret.value.trim();
    if (!clientId) {
      setStatus("Enter a Google OAuth client ID.", "error");
      fields.clientId.focus();
      return;
    }
    if (!clientSecret) {
      setStatus("Enter the Google OAuth client secret.", "error");
      fields.clientSecret.focus();
      return;
    }

    setBusy(true);
    setStatus("Saving credentials...", "");
    try {
      const next = await invoke("youtube_credentials_save", {
        clientId,
        clientSecret,
      });
      updateFromStatus(next);
      if (!next.managedServer) {
        setStatus(
          "Saved. Dev mode uses an external server, so restart it with these values to apply them.",
          "warn",
        );
        return;
      }
      setStatus("Saved. Restarting the local server...", "ok");
      const ready = await waitForServer();
      setStatus(
        ready
          ? "Saved. The server is using the new OAuth client. Sign in to YouTube again."
          : "Saved, but the server is taking longer to restart. Reload the app if sign-in fails.",
        ready ? "ok" : "warn",
      );
    } catch (error) {
      setStatus(String(error || "Could not save the credentials."), "error");
    } finally {
      setBusy(false);
    }
  }

  async function clear() {
    if (busy || !available) return;
    if (typeof window.__MIXCHAT_CONFIRM__ !== "function") {
      setStatus("Could not open the confirmation dialog.", "error");
      return;
    }
    const confirmed = await window.__MIXCHAT_CONFIRM__(
      "Remove the custom OAuth client and use the built-in one?",
      { confirmLabel: "Remove", destructive: true },
    );
    if (!confirmed) return;

    setBusy(true);
    setStatus("Removing custom credentials...", "");
    try {
      const next = await invoke("youtube_credentials_clear");
      updateFromStatus(next);
      if (!next.managedServer) {
        setStatus(
          "Removed. Dev mode uses an external server, so restart it with the built-in values to apply them.",
          "warn",
        );
        return;
      }
      setStatus("Saved. Restarting the local server...", "ok");
      const ready = await waitForServer();
      setStatus(
        ready
          ? "The built-in OAuth client is active again. Sign in to YouTube again."
          : "Credentials removed, but the server is taking longer to restart. Reload the app if sign-in fails.",
        ready ? "ok" : "warn",
      );
    } catch (error) {
      setStatus(String(error || "Could not remove the credentials."), "error");
    } finally {
      setBusy(false);
    }
  }

  function close() {
    // Escape, the overlay, and the close button all land here. Keep the dialog
    // mounted while a save or clear is restarting the server so the result is
    // still visible.
    if (busy || !overlay) return;
    overlay.remove();
    overlay = null;
    panel = null;
    fields = null;
    status = null;
    if (opener && opener.isConnected) {
      try {
        opener.focus();
      } catch (error) {
        // The opener may no longer accept focus.
      }
    }
    opener = null;
  }

  function trapFocus(event) {
    if (event.key !== "Tab" || !panel) return;
    const focusable = Array.from(
      panel.querySelectorAll("button:not([disabled]), input:not([disabled]), a[href]"),
    ).filter((node) => node.offsetParent !== null);
    if (!focusable.length) return;
    const first = focusable[0];
    const last = focusable[focusable.length - 1];
    if (event.shiftKey && document.activeElement === first) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && document.activeElement === last) {
      event.preventDefault();
      first.focus();
    }
  }

  async function open() {
    if (overlay) {
      if (fields) fields.clientId.focus();
      return;
    }

    ensureStyle();
    opener = document.activeElement;

    const clientIdInput = el("input", {
      className: "mxc-settings-input",
      type: "text",
      spellcheck: "false",
      autocomplete: "off",
      placeholder: "1234567890-abc.apps.googleusercontent.com",
      "aria-label": "Google OAuth client ID",
    });
    const secretInput = el("input", {
      className: "mxc-settings-input",
      type: "password",
      spellcheck: "false",
      autocomplete: "off",
      "aria-label": "Google OAuth client secret",
    });
    const showSecret = el(
      "button",
      {
        className: "mxc-settings-button",
        type: "button",
        "aria-label": "Show or hide the client secret",
        onclick: () => {
          const hidden = secretInput.type === "password";
          secretInput.type = hidden ? "text" : "password";
          showSecret.textContent = hidden ? "Hide" : "Show";
        },
      },
      "Show",
    );
    const redirect = el("code");
    const statusLine = el("p", {
      className: "mxc-settings-status",
      role: "status",
      "aria-live": "polite",
    });
    const pathLine = el("p", {
      className: "mxc-settings-path",
      text: "",
    });
    const saveButton = el(
      "button",
      {
        className: "mxc-settings-button",
        type: "button",
        "data-variant": "primary",
        onclick: () => void save(),
      },
      "Save and restart",
    );
    const clearButton = el(
      "button",
      {
        className: "mxc-settings-button",
        type: "button",
        "data-variant": "danger",
        hidden: true,
        onclick: () => void clear(),
      },
      "Use built-in credentials",
    );
    const closeButton = el(
      "button",
      {
        className: "mxc-settings-button",
        type: "button",
        onclick: close,
      },
      "Close",
    );

    fields = {
      clientId: clientIdInput,
      clientSecret: secretInput,
      showSecret,
      save: saveButton,
      clear: clearButton,
      close: closeButton,
      status: statusLine,
      redirect,
      path: pathLine,
    };

    panel = el(
      "section",
      {
        className: "mxc-settings-panel",
        role: "dialog",
        "aria-modal": "true",
        "aria-labelledby": "mxc-settings-title",
        onkeydown: (event) => {
          if (event.key === "Escape") {
            event.preventDefault();
            close();
          } else if (event.key === "Enter" && (event.ctrlKey || event.metaKey)) {
            event.preventDefault();
            void save();
          } else {
            trapFocus(event);
          }
        },
      },
      el(
        "h2",
        { className: "mxc-settings-title", id: "mxc-settings-title" },
        "YouTube OAuth credentials",
      ),
      el(
        "p",
        { className: "mxc-settings-intro" },
        "Use your own Google OAuth client so YouTube sign-in uses your Google Cloud project and its quotas. Create an OAuth client of type Desktop app in the ",
        el(
          "a",
          {
            href: "https://console.cloud.google.com/apis/credentials",
            target: "_blank",
            rel: "noreferrer",
          },
          "Google Cloud credentials page",
        ),
        ", then paste the client ID and secret here. Desktop-app clients accept the loopback redirect below without registering it.",
      ),
      el(
        "p",
        { className: "mxc-settings-hint" },
        el(
          "button",
          {
            className: "mxc-settings-link",
            type: "button",
            onclick: () => void openHelp(),
          },
          "How to get these credentials",
        ),
        " opens a step-by-step guide in a separate window.",
      ),
      el(
        "div",
        { className: "mxc-settings-field" },
        el("label", { className: "mxc-settings-label" }, "Client ID"),
        clientIdInput,
      ),
      el(
        "div",
        { className: "mxc-settings-field" },
        el("label", { className: "mxc-settings-label" }, "Client secret"),
        el("div", { className: "mxc-settings-secret-row" }, secretInput, showSecret),
      ),
      el(
        "p",
        { className: "mxc-settings-hint" },
        "Loopback redirect URI: ",
        redirect,
        ". No registration is needed for a Desktop app client. Google treats desktop-app client secrets as non-confidential. The value is stored on this computer and is never shown again after saving.",
      ),
      el(
        "p",
        { className: "mxc-settings-hint" },
        "Saving restarts the local server. Sign in to YouTube again after switching clients. Existing YouTube sessions were issued to the previous client and will not refresh.",
      ),
      statusLine,
      el(
        "div",
        { className: "mxc-settings-actions" },
        saveButton,
        clearButton,
        el("span", { className: "mxc-settings-spacer" }),
        closeButton,
      ),
      pathLine,
    );

    overlay = el(
      "div",
      {
        className: "mxc-settings-overlay",
        onclick: (event) => {
          if (event.target === overlay) close();
        },
      },
      panel,
    );
    document.body.appendChild(overlay);

    setStatus("Loading saved credentials...", "");
    try {
      const next = await invoke("youtube_credentials_status");
      updateFromStatus(next);
      setBusy(false);
      if (!next.enabled) {
        setStatus("YouTube integrations are disabled in this build.", "warn");
      } else {
        setStatus(
          next.configured
            ? "Custom credentials are active. Enter a new secret to replace them."
            : "Using the built-in OAuth client.",
          "",
        );
      }
    } catch (error) {
      setStatus(String(error || "Could not load the saved credentials."), "error");
    }
    clientIdInput.focus();
  }

  window.__MIXCHAT_SETTINGS__ = { open, close };
})();
