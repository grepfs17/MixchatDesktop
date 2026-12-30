(() => {
  if (window.__MIXCHAT_MENU__) return;

  // Copy, cut, and select all run in-page because they act on this webview's
  // own selection, not on shell state. Paste is the exception: webviews refuse
  // script-initiated clipboard reads, so it asks the shell for the text.
  const EDIT_ACTIONS = {
    copy: "copy",
    cut: "cut",
    "select-all": "selectAll",
  };

  const css = `
.mxc-menu-overlay {
  position: fixed;
  inset: 0;
  z-index: 2147483647;
}
.mxc-menu {
  position: absolute;
  min-width: 220px;
  max-width: min(340px, calc(100vw - 16px));
  max-height: calc(100vh - 16px);
  overflow-y: auto;
  padding: 8px;
  background: var(--color-bg-secondary, #141417);
  border: 1px solid color-mix(in srgb, var(--color-text-primary, #f1f5f9) 8%, transparent);
  border-radius: var(--radius-xl, 0);
  box-shadow: var(--shadow-lg, 0 20px 25px -5px rgba(0, 0, 0, 0.5));
  color: var(--color-text-primary, #f1f5f9);
  font-family: var(--font-ui, "Figtree", -apple-system, BlinkMacSystemFont, "Segoe UI", system-ui, sans-serif);
  font-size: 13px;
  line-height: 1.4;
  user-select: none;
}
.mxc-menu-item {
  display: flex;
  align-items: center;
  gap: 28px;
  width: 100%;
  padding: 8px 12px;
  border: 0;
  border-radius: var(--radius-md, 0);
  background: transparent;
  color: inherit;
  font: inherit;
  text-align: left;
  cursor: default;
  transition: background 0.15s ease, color 0.15s ease, box-shadow 0.12s ease;
}
.mxc-menu-item:hover,
.mxc-menu-item:focus-visible {
  background: var(--color-bg-hover, #292930);
  color: var(--color-text-white, #fff);
  box-shadow: inset 3px 0 0 var(--color-accent, #9e4073);
  outline: none;
}
.mxc-menu-label {
  flex: 1 1 auto;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.mxc-menu-shortcut {
  flex: 0 0 auto;
  color: var(--color-text-secondary, #94a3b8);
  font-size: 12px;
}
.mxc-menu-chevron {
  flex: 0 0 auto;
  color: var(--color-text-secondary, #94a3b8);
  font-size: 14px;
  line-height: 1;
  transition: transform 0.15s ease;
}
.mxc-menu-submenu-trigger[aria-expanded="true"] .mxc-menu-chevron {
  transform: rotate(90deg);
}
.mxc-menu-submenu-items {
  margin: 2px 0 4px 12px;
  padding-left: 6px;
  border-left: 1px solid var(--color-border-medium, #2a2a32);
}
.mxc-menu-submenu-items[hidden] {
  display: none;
}
.mxc-menu-sep {
  height: 1px;
  margin: 5px 0;
  background: var(--color-border-medium, #2a2a32);
}
`;

  let overlay = null;
  let menu = null;
  // Focused element before the menu took focus, put back on dismissal.
  let previousFocus = null;
  let submenuSequence = 0;

  function invoke(command, args) {
    const internals = window.__TAURI_INTERNALS__;
    if (!internals || typeof internals.invoke !== "function") {
      return Promise.resolve(undefined);
    }
    return internals.invoke(command, args).catch(() => undefined);
  }

  function close(restoreFocus) {
    if (!overlay) return;
    overlay.style.display = "none";
    if (restoreFocus && previousFocus && previousFocus.isConnected) {
      try {
        previousFocus.focus();
      } catch (error) {
        // A detached or unfocusable element simply keeps no focus.
      }
    }
    previousFocus = null;
  }

  // Text input of the right shape, as opposed to a checkbox or a slider.
  function isTextInput(element) {
    if (!element || element.tagName !== "INPUT") return false;
    const type = (element.type || "text").toLowerCase();
    return ["text", "search", "url", "tel", "email", "password", "number"].includes(type);
  }

  // execCommand covers contenteditable and most inputs in one call and fires
  // the input event itself. setRangeText is the fallback for engines that only
  // allow insertText inside an editable region.
  function insertText(text) {
    try {
      if (document.execCommand("insertText", false, text)) return true;
    } catch (error) {
      // Fall through to the direct edit below.
    }
    const element = document.activeElement;
    if (!element || (element.tagName !== "TEXTAREA" && !isTextInput(element))) return false;
    try {
      const start = element.selectionStart ?? element.value.length;
      const end = element.selectionEnd ?? start;
      element.setRangeText(text, start, end, "end");
      element.dispatchEvent(new Event("input", { bubbles: true }));
      return true;
    } catch (error) {
      return false;
    }
  }

  async function paste() {
    const text = await invoke("read_clipboard_text");
    if (typeof text === "string" && text) insertText(text);
  }

  function activate(id) {
    // Restore focus first so copy and cut read the selection the menu opened
    // over, and so paste lands in the element the user was editing.
    close(true);
    if (EDIT_ACTIONS[id]) {
      try {
        document.execCommand(EDIT_ACTIONS[id]);
      } catch (error) {
        // Ignore unsupported clipboard commands.
      }
      return;
    }
    if (id === "paste") {
      paste();
      return;
    }
    invoke("menu_action", { id });
  }

  function toggleSubmenu(wrapper, open, focusInside) {
    const trigger = wrapper.firstElementChild;
    const submenu = wrapper.lastElementChild;
    if (!trigger || !submenu || trigger === submenu) return;
    const next = typeof open === "boolean" ? open : submenu.hidden;
    trigger.setAttribute("aria-expanded", next ? "true" : "false");
    submenu.hidden = !next;
    if (next && focusInside) {
      const first = Array.from(submenu.querySelectorAll(".mxc-menu-item")).find(
        (item) => !item.closest("[hidden]"),
      );
      if (first) first.focus();
    }
  }

  function build(items, container = menu) {
    container.textContent = "";
    for (const item of items) {
      if (item.type === "separator") {
        const sep = document.createElement("div");
        sep.className = "mxc-menu-sep";
        sep.setAttribute("role", "separator");
        container.appendChild(sep);
        continue;
      }

      if (item.type === "submenu") {
        const submenuId = `mxc-submenu-${++submenuSequence}`;
        const wrapper = document.createElement("div");
        wrapper.className = "mxc-menu-submenu";

        const button = document.createElement("button");
        button.type = "button";
        button.className = "mxc-menu-item mxc-menu-submenu-trigger";
        button.setAttribute("role", "menuitem");
        button.setAttribute("aria-expanded", "false");
        button.setAttribute("aria-controls", submenuId);

        const label = document.createElement("span");
        label.className = "mxc-menu-label";
        label.textContent = item.label;
        button.appendChild(label);

        const chevron = document.createElement("span");
        chevron.className = "mxc-menu-chevron";
        chevron.setAttribute("aria-hidden", "true");
        chevron.textContent = "›";
        button.appendChild(chevron);

        const submenu = document.createElement("div");
        submenu.id = submenuId;
        submenu.className = "mxc-menu-submenu-items";
        submenu.setAttribute("role", "group");
        submenu.setAttribute("aria-label", item.label);
        submenu.hidden = true;
        build(item.items || [], submenu);

        button.addEventListener("click", () => toggleSubmenu(wrapper));
        wrapper.appendChild(button);
        wrapper.appendChild(submenu);
        container.appendChild(wrapper);
        continue;
      }

      const button = document.createElement("button");
      button.type = "button";
      button.className = "mxc-menu-item";
      button.dataset.id = item.id;
      button.setAttribute("role", "menuitem");

      const label = document.createElement("span");
      label.className = "mxc-menu-label";
      label.textContent = item.label;
      button.appendChild(label);

      if (item.shortcut) {
        const shortcut = document.createElement("span");
        shortcut.className = "mxc-menu-shortcut";
        shortcut.textContent = item.shortcut;
        button.appendChild(shortcut);
      }

      button.addEventListener("click", () => activate(item.id));
      container.appendChild(button);
    }
  }

  function position(x, y) {
    const width = menu.offsetWidth;
    const height = menu.offsetHeight;
    const viewportWidth = window.innerWidth;
    const viewportHeight = window.innerHeight;
    const left = Math.min(Math.max(0, x), Math.max(0, viewportWidth - width));
    const top = Math.min(Math.max(0, y), Math.max(0, viewportHeight - height));
    menu.style.left = left + "px";
    menu.style.top = top + "px";
  }

  function menuItems() {
    return Array.from(menu.querySelectorAll(".mxc-menu-item")).filter(
      (item) => !item.closest("[hidden]"),
    );
  }

  function focusRelative(step) {
    const list = menuItems();
    if (!list.length) return;
    let index = list.indexOf(document.activeElement);
    if (index < 0) index = step > 0 ? list.length - 1 : 0;
    list[(index + step + list.length) % list.length].focus();
  }

  function focusEdge(target) {
    const list = menuItems();
    const element = target === "last" ? list[list.length - 1] : list[0];
    if (element) element.focus();
  }

  function open(payload) {
    if (!document.body) return;
    const wasOpen = !!overlay && overlay.style.display !== "none";
    if (!overlay) {
      const style = document.createElement("style");
      style.textContent = css;
      (document.head || document.documentElement).appendChild(style);

      overlay = document.createElement("div");
      overlay.className = "mxc-menu-overlay";
      overlay.addEventListener("click", (event) => {
        if (event.target === overlay) close(true);
      });

      menu = document.createElement("div");
      menu.className = "mxc-menu";
      menu.setAttribute("role", "menu");
      overlay.appendChild(menu);
      document.body.appendChild(overlay);
    }

    if (!wasOpen) {
      const active = document.activeElement;
      previousFocus = active && active !== document.body ? active : null;
    }

    build(payload.items || []);
    overlay.style.display = "";
    position(payload.x || 0, payload.y || 0);

    const first = menu.querySelector(".mxc-menu-item");
    if (first) first.focus();
  }

  function onKeydown(event) {
    if (!overlay || overlay.style.display === "none") return;
    // The open menu is modal: page shortcuts must not fire behind it.
    event.stopPropagation();

    if (event.key === "Escape") {
      event.preventDefault();
      const active = document.activeElement;
      const panel = active && active.closest(".mxc-menu-submenu-items");
      if (panel) {
        const wrapper = panel.closest(".mxc-menu-submenu");
        if (wrapper) {
          toggleSubmenu(wrapper, false, false);
          const trigger = wrapper.firstElementChild;
          if (trigger) trigger.focus();
          return;
        }
      }
      if (
        active &&
        active.classList.contains("mxc-menu-submenu-trigger") &&
        active.getAttribute("aria-expanded") === "true"
      ) {
        const wrapper = active.closest(".mxc-menu-submenu");
        if (wrapper) {
          toggleSubmenu(wrapper, false, false);
          return;
        }
      }
      close(true);
      return;
    }
    if (event.key === "ArrowRight") {
      const wrapper =
        document.activeElement && document.activeElement.closest(".mxc-menu-submenu");
      if (wrapper && document.activeElement.classList.contains("mxc-menu-submenu-trigger")) {
        event.preventDefault();
        toggleSubmenu(wrapper, true, true);
        return;
      }
    }
    if (event.key === "ArrowLeft") {
      const panel = document.activeElement && document.activeElement.closest(".mxc-menu-submenu-items");
      if (panel) {
        const wrapper = panel.closest(".mxc-menu-submenu");
        if (wrapper) {
          event.preventDefault();
          toggleSubmenu(wrapper, false, false);
          const trigger = wrapper.firstElementChild;
          if (trigger) trigger.focus();
          return;
        }
      }
    }
    if (event.key === "ArrowDown" || (event.key === "Tab" && !event.shiftKey)) {
      event.preventDefault();
      focusRelative(1);
      return;
    }
    if (event.key === "ArrowUp" || (event.key === "Tab" && event.shiftKey)) {
      event.preventDefault();
      focusRelative(-1);
      return;
    }
    if (event.key === "Home") {
      event.preventDefault();
      focusEdge("first");
      return;
    }
    if (event.key === "End") {
      event.preventDefault();
      focusEdge("last");
      return;
    }
    // Enter and Space reach the focused item as its default action, and
    // modifier combinations stay in the menu, so nothing else needs a guard.
  }

  function isOpen() {
    return !!overlay && overlay.style.display !== "none";
  }

  document.addEventListener("keydown", onKeydown, true);
  window.addEventListener("blur", () => {
    // Focus can move between webviews while the app stays active, and a focus
    // change queued before the menu opened can arrive just after it. Only
    // dismiss once focus has actually left this webview.
    setTimeout(() => {
      if (isOpen() && !document.hasFocus()) close(true);
    }, 0);
  });
  window.addEventListener("resize", () => close());
  window.addEventListener("scroll", (event) => {
    if (!isOpen()) return;
    // Ignore scrolling inside the menu or nested widgets such as a live chat.
    // Only scrolling the page itself moves what the menu was anchored to.
    if (overlay.contains(event.target)) return;
    const target = event.target;
    if (
      target === document ||
      target === document.documentElement ||
      target === document.body ||
      target === window
    ) {
      close(true);
    }
  }, true);

  window.__MIXCHAT_MENU__ = { open, close };
})();
