(() => {
  if (window.__MIXCHAT_RESIZE__) return;
  // macOS keeps its native decorations, so its edge resize already works and
  // the overlays would only block the traffic lights.
  if (/Macintosh/.test(navigator.userAgent)) return;

  // The window has no OS frame, and the content webview covers the client
  // area, so the native edge hit test never sees the pointer. These thin
  // overlays claim the outer pixels and ask the shell to start a resize drag.
  const EDGES = [
    { direction: "w", css: "top:0;left:0;bottom:0;width:4px;cursor:ew-resize" },
    { direction: "e", css: "top:0;right:0;bottom:0;width:4px;cursor:ew-resize" },
    { direction: "s", css: "left:0;right:0;bottom:0;height:4px;cursor:ns-resize" },
    { direction: "sw", css: "left:0;bottom:0;width:8px;height:8px;cursor:nesw-resize" },
    { direction: "se", css: "right:0;bottom:0;width:8px;height:8px;cursor:nwse-resize" },
  ];

  function invoke(command, args) {
    const internals = window.__TAURI_INTERNALS__;
    if (!internals || typeof internals.invoke !== "function") return;
    internals.invoke(command, args).catch(() => {});
  }

  function mount() {
    if (!document.body) return;
    for (const edge of EDGES) {
      const zone = document.createElement("div");
      zone.setAttribute("aria-hidden", "true");
      zone.style.cssText =
        "position:fixed;z-index:2147483600;user-select:none;" + edge.css;
      zone.addEventListener("mousedown", (event) => {
        if (event.button !== 0) return;
        event.preventDefault();
        event.stopPropagation();
        invoke("window_start_resize", { direction: edge.direction });
      });
      document.body.appendChild(zone);
    }
  }

  window.__MIXCHAT_RESIZE__ = true;

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", mount, { once: true });
  } else {
    mount();
  }
})();
