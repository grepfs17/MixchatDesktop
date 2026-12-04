(() => {
  if (window.__MIXCHAT_ALERT__) return;

  // tauri-plugin-dialog replaces window.alert with an IPC call, but this app
  // grants no plugin permissions, so every alert throws "dialog.message not
  // allowed" and the message is lost. Render it in the page instead.
  const css = `
.mxc-alert {
  width: min(460px, calc(100vw - 32px));
  max-height: calc(100vh - 32px);
  padding: 0;
  border: 1px solid var(--color-border-medium, #2a2a32);
  border-radius: var(--radius-lg, 0);
  background: var(--color-bg-secondary, #141417);
  color: var(--color-text-primary, #f1f5f9);
  font-family: var(--font-ui, -apple-system, BlinkMacSystemFont, "Segoe UI", system-ui, sans-serif);
  font-size: 13px;
  line-height: 1.5;
  box-shadow: var(--shadow-lg, 0 20px 25px -5px rgba(0, 0, 0, 0.5));
}
.mxc-alert::backdrop { background: rgba(0, 0, 0, 0.55); }
.mxc-alert-body {
  margin: 0;
  padding: 18px 18px 14px;
  max-height: 60vh;
  overflow-y: auto;
  white-space: pre-wrap;
  overflow-wrap: anywhere;
}
.mxc-alert-actions {
  display: flex;
  justify-content: flex-end;
  padding: 0 18px 16px;
}
.mxc-alert-ok {
  padding: 6px 16px;
  border: 1px solid var(--color-border-medium, #2a2a32);
  border-radius: var(--radius-md, 0);
  background: var(--color-bg-hover, #292930);
  color: inherit;
  font: inherit;
  cursor: pointer;
}
.mxc-alert-ok:hover { background: var(--color-bg-tertiary, #1c1c20); }
.mxc-alert-ok:focus-visible {
  outline: 2px solid var(--color-accent, #9e4073);
  outline-offset: 2px;
}
`;

  let style = null;
  function ensureStyle() {
    if (style && style.isConnected) return;
    style = document.createElement("style");
    style.textContent = css;
    (document.head || document.documentElement).appendChild(style);
  }

  function showAlert(message) {
    const text = String(message ?? "");
    const host = document.body || document.documentElement;
    if (!host) {
      console.error(text);
      return;
    }
    ensureStyle();

    const dialog = document.createElement("dialog");
    dialog.className = "mxc-alert";
    dialog.setAttribute("aria-label", "Mixchat message");

    const body = document.createElement("p");
    body.className = "mxc-alert-body";
    body.textContent = text;

    const actions = document.createElement("div");
    actions.className = "mxc-alert-actions";

    const ok = document.createElement("button");
    ok.type = "button";
    ok.className = "mxc-alert-ok";
    ok.textContent = "OK";
    ok.addEventListener("click", () => dialog.close());

    actions.appendChild(ok);
    dialog.append(body, actions);
    dialog.addEventListener("close", () => dialog.remove());
    host.appendChild(dialog);
    dialog.showModal();
    ok.focus();
  }

  window.__MIXCHAT_ALERT__ = showAlert;
  window.alert = (message) => showAlert(message);
})();
