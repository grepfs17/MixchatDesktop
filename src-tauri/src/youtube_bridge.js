(() => {
  const trusted = () => window === top && location.origin === "https://www.youtube.com" &&
    location.pathname === "/live_chat";
  if (!trusted()) return;

  let generation = crypto.randomUUID();
  let href = location.href;
  let active;
  let events = [];
  function session() {
    if (!trusted()) return null;
    if (href !== location.href) reset();
    const video = new URL(href).searchParams.get("v");
    return video ? { generation, video, href } : null;
  }
  function matches(expected) {
    const current = session();
    return current && current.generation === expected.generation && current.href === expected.href;
  }
  function reset() {
    if (active) finish(active, { ok: false, error: "chat changed" });
    active = null;
    generation = crypto.randomUUID();
    href = location.href;
  }
  window.addEventListener("pagehide", reset);
  window.addEventListener("popstate", reset);
  if (window.navigation) {
    window.navigation.addEventListener("currententrychange", () => {
      if (href !== location.href) reset();
    });
  } else {
    for (const method of ["replaceState", "pushState"]) {
      const original = history[method];
      history[method] = function (...args) {
        const result = original.apply(this, args);
        if (href !== location.href) reset();
        return result;
      };
    }
  }

  const initial = session();
  if (initial) events.push({ kind: "hello", videoId: initial.video, href, title: document.title });
  const fetch = window.fetch.bind(window);
  window.fetch = function (input, init) {
    const url = typeof input === "string" ? input : input?.url;
    const owner = session();
    const response = fetch(input, init);
    if (owner && url?.includes("/youtubei/v1/live_chat/get_live_chat") &&
        !url.includes("get_live_chat_replay")) {
      response.then(r => r.clone().json()).then(data => {
        if (matches(owner)) events.push({ kind: "messages", videoId: owner.video, href, response: data });
      }).catch(() => {});
    }
    return response;
  };

  function roots(root, visit) {
    visit(root);
    if (root.shadowRoot) roots(root.shadowRoot, visit);
    for (const el of root.querySelectorAll("*")) {
      if (el.shadowRoot) roots(el.shadowRoot, visit);
    }
  }
  function all(selector, root = document) {
    const result = [];
    roots(root, node => result.push(...node.querySelectorAll(selector)));
    return result;
  }
  const text = el => (el?.textContent || "").replace(/\s+/g, " ").trim();
  const normalize = name => name.trim().replace(/^@/, "").toLowerCase();
  const visible = el => el.getClientRects().length && getComputedStyle(el).visibility !== "hidden";

  // The signed-in popout can render an AutoMod hold from its initial page
  // data, before any get_live_chat response passes through the fetch wrapper.
  // Read the renderer's raw data back from the DOM so the server still sees it.
  let lastAutoModScan = 0;
  function scanAutoMod() {
    const owner = session();
    if (!owner) return;
    const now = Date.now();
    if (now - lastAutoModScan < 2000) return;
    lastAutoModScan = now;
    const root = all("yt-live-chat-app")[0] || all("yt-live-chat-renderer")[0] || document;
    const viewerName = root.viewerName ||
      all("yt-live-chat-item-list-renderer", root)[0]?.viewerName;
    for (const el of all("yt-live-chat-auto-mod-message-renderer", root)) {
      const data = el.data;
      if (!data?.autoModeratedItem) continue;
      // Keep only the fields the server parses. Polymer may attach extra
      // non-JSON state that would break the bridge's eval serialization.
      const item = {
        id: data.id,
        timestampUsec: data.timestampUsec,
        headerText: data.headerText,
        autoModeratedItem: data.autoModeratedItem,
        moderationButtons: data.moderationButtons,
      };
      events.push({
        kind: "messages",
        videoId: owner.video,
        href,
        response: {
          continuationContents: {
            liveChatContinuation: {
              viewerName: el.viewerName || viewerName || undefined,
              actions: [{
                addChatItemAction: {
                  item: { liveChatAutoModMessageRenderer: item },
                },
              }],
            },
          },
        },
      });
    }
  }

  const rows = "yt-live-chat-text-message-renderer,yt-live-chat-paid-message-renderer," +
    "yt-live-chat-membership-item-renderer,yt-live-chat-paid-sticker-renderer";
  function findRow(author) {
    return all(rows).reverse().find(row => normalize(text(all("#author-name", row)[0])) === normalize(author));
  }

  // Follow accessibility ownership when YouTube renders controls outside the row.
  function controls(a, selector) {
    const found = new Set();
    const visited = new Set();
    function scan(root) {
      if (visited.has(root)) return;
      visited.add(root);
      if (root.matches?.(selector)) found.add(root);
      all(selector, root).forEach(el => found.add(el));
      for (const el of [root, ...all("[aria-controls],[aria-owns]", root)]) {
        for (const attr of ["aria-controls", "aria-owns"]) {
          for (const id of (el.getAttribute?.(attr) || "").split(/\s+/).filter(Boolean)) {
            const target = el.getRootNode().getElementById?.(id) || document.getElementById(id);
            if (target) scan(target);
          }
        }
      }
    }
    scan(a.row);
    for (const target of a.targets) scan(target);
    // Polymer dropdowns can point back to a trigger across a shadow boundary.
    for (const overlay of all("tp-yt-iron-dropdown,tp-yt-paper-dialog,yt-live-chat-menu-popup-renderer")) {
      let anchor = overlay.positionTarget || overlay.invokerElement;
      while (anchor) {
        if (anchor === a.row || a.targets.has(anchor)) { scan(overlay); break; }
        anchor = anchor.parentNode || anchor.host;
      }
    }
    return [...found].filter(visible);
  }
  function seconds(label) {
    const match = label.match(/(\d+)\s*(seconds?|secs?|s|minutes?|mins?|m|hours?|hrs?|h|days?|d)\b/i);
    return match && Number(match[1]) * ({s:1, m:60, h:3600, d:86400})[match[2][0].toLowerCase()];
  }
  function menuElement(el) {
    let node = el;
    while (node) {
      const tag = String(node.tagName || "").toLowerCase();
      if (tag.includes("menu") || tag.includes("dropdown") || tag.includes("dialog") ||
          tag.includes("paper-item") || tag.includes("radio") || tag.includes("option")) return true;
      node = node.parentNode || node.getRootNode?.().host;
    }
    return false;
  }
  function clickable(el) {
    let node = el;
    while (node) {
      const tag = String(node.tagName || "").toLowerCase();
      if (["tp-yt-paper-item", "tp-yt-paper-radio-button", "ytd-menu-service-item-renderer",
        "ytd-menu-navigation-item-renderer", "ytd-button-renderer", "tp-yt-paper-button",
        "button", "a", "option", "input"].includes(tag)) return node;
      node = node.parentNode || node.getRootNode?.().host;
    }
    return el;
  }

  function finish(a, result) {
    a.observer?.disconnect();
    clearTimeout(a.timer);
    a.result = result;
    return result;
  }
  function fail(a, reason) {
    return finish(a, { ok: false, indeterminate: a.stage === "applied", error: reason });
  }
  function click(a, el, next) {
    if (!matches(a.owner) || Date.now() >= a.deadline || !el.isConnected)
      return fail(a, "chat or control changed");
    if (next !== "applied") {
      let previous = [];
      if (next === "confirm") {
        if (a.hide) previous = confirmButtons(a);
      } else if (next === "duration") {
        previous = durationButtons(a);
      } else {
        previous = controls(a, items);
      }
      a.priorButtons = new Set(previous);
    }
    a.stage = next;
    a.targets.add(el);
    try { el.click(); } catch (error) { return fail(a, String(error)); }
  }

  const items = "ytd-menu-service-item-renderer,yt-live-chat-menu-service-item-renderer,tp-yt-paper-item,[role=menuitem],button";
  const notices = "[role=status],[role=alert],tp-yt-paper-toast,yt-notification-action-renderer," +
    "yt-live-chat-toast-renderer,ytd-toast-renderer";
  function durationButtons(a) {
    const found = [];
    const seen = new Set();
    for (const el of all("*")) {
      if (!menuElement(el) || !visible(el)) continue;
      const target = clickable(el);
      if (target === el && !el.matches?.("button,a,input,option")) continue;
      const label = text(el);
      if (!label || label.length > 60 || seconds(label) !== a.cmd.seconds) continue;
      if (seen.has(target)) continue;
      seen.add(target);
      found.push(el);
    }
    return found
      .sort((x, y) => text(x).length - text(y).length)
      .map(el => clickable(el));
  }
  function confirmButtons(a) {
    const selector = "yt-confirm-dialog-renderer,ytd-confirm-dialog-renderer,tp-yt-paper-dialog,[role=dialog]";
    const dialogs = new Set(controls(a, selector));
    for (const dialog of all(selector)) if (visible(dialog)) dialogs.add(dialog);
    const label = a.hide
      ? /^(hide|hide user|hide user (on|from) (this |the )?channel|confirm|yes|ok)$/i
      : /^((put|set) user (in|on) timeout|timeout|time out|confirm|yes|ok)$/i;
    const labelText = el => text(el) || el.getAttribute?.("aria-label") || "";
    const matches = el => label.test(labelText(el));
    const found = new Set(
      [...dialogs].flatMap(dialog => all("button,tp-yt-paper-button,[role=button]", dialog))
        .filter(el => visible(el) && matches(el)),
    );
    if (!found.size) {
      for (const el of all("*")) {
        if (!menuElement(el) || !visible(el)) continue;
        const textContent = text(el) || el.getAttribute?.("aria-label") || "";
        if (!textContent || textContent.length > 40 || !label.test(textContent)) continue;
        const target = clickable(el);
        if (target === el && !el.matches?.("button,a,input,option")) continue;
        found.add(target);
      }
    }
    return [...found];
  }
  function findNotice(a) {
    const author = normalize(a.cmd.author);
    const verb = a.hide ? "hidden" : "timed out";
    const endings = a.hide ? ["", " from this channel", " on this channel", " from the channel"] : [""];
    return all(notices).find(el => {
      const label = text(el);
      if (!visible(el) || label === a.before.get(el)) return false;
      const message = normalize(label).replace(/[.!]$/, "");
      // YouTube's channel-hide toast often omits the author name and uses
      // future tense. Accept the exact copy so a completed hide is not
      // reported as an error. Other hide notices still require the author.
      if (a.hide && (
        ((a.stage === "confirm" || a.stage === "applied") &&
          /this user'?s messages will be hidden/.test(message)) ||
        (!/\bwill be\b/.test(message) &&
          /hidden.*(from|on) (this |the )?(chat|channel)/.test(message))
      )) return true;
      if (!message.includes(author)) return false;
      if (a.hide ? /\bhid(den)?\b/.test(message) : /\btimed out\b/.test(message)) return true;
      return endings.some(end => [" ", " was ", " is ", " has been "].some(join =>
        message === author + join + verb + end));
    });
  }
  function advance(a) {
    if (a.result) return a.result;
    try {
      if (!matches(a.owner) || Date.now() >= a.deadline) return fail(a, a.stage + " did not complete");
      roots(document, root => {
        if (!a.seen.has(root)) {
          a.observer.observe(root, { subtree: true, childList: true, attributes: true, characterData: true });
          a.seen.add(root);
        }
      });
      const notice = findNotice(a);
      if (notice) return finish(a, { ok: true, label: text(notice) });
      if (a.stage === "applied") {
        // Wait for the notice checked above.
      } else if (!a.row.isConnected || normalize(text(all("#author-name", a.row)[0])) !== normalize(a.cmd.author)) {
        return fail(a, "author row changed");
      } else if (a.stage === "menu") {
        const item = controls(a, items).find(el => !a.priorButtons.has(el) && (a.hide
          ? /^hide user (on|from) (this )?channel$/i
          : /^(put|set) user (in|on) timeout$|^(timeout|time out)( user)?$/i).test(text(el)));
        if (item) click(a, item, a.hide ? "confirm" : "duration");
      } else if (a.stage === "duration") {
        const item = durationButtons(a).find(el => !a.priorButtons.has(el) && seconds(text(el)) === a.cmd.seconds);
        if (item) click(a, item, "confirm");
      } else if (a.stage === "confirm") {
        const button = confirmButtons(a).find(el => !a.priorButtons.has(el));
        if (button) {
          a.before = new Map(all(notices).filter(visible).map(el => [el, text(el)]));
          click(a, button, "applied");
        }
      }
      return a.result || true;
    } catch (error) {
      return fail(a, String(error));
    }
  }

  window.__MIXCHAT_BRIDGE_ACTION__ = {
    session,
    drain() { scanAutoMod(); return events.splice(0); },
    handback(owner) { if (matches(owner)) location.assign(owner.href); },
    start(owner, cmd, deadline) {
      if (!matches(owner) || Date.now() >= deadline) return { ok: false, error: "chat changed" };
      if (active && !active.result) {
        advance(active);
        if (!active.result) return { ok: false, error: "previous action still active" };
      }
      if (!["timeoutUser","hideUser"].includes(cmd.type) || !cmd.author)
        return { ok: false, error: "invalid moderation command" };
      const row = findRow(cmd.author);
      const menu = row && all("#menu,#menu-button", row)[0];
      if (!menu) return { ok: false, error: "author row or menu not found" };
      const a = active = { owner, cmd, row, targets: new Set(), seen: new WeakSet(),
        hide: cmd.type === "hideUser", deadline,
        before: new Map(all(notices).filter(visible).map(el => [el, text(el)])) };
      a.observer = new MutationObserver(() => advance(a));
      a.timer = setTimeout(() => advance(a), Math.max(0, deadline - Date.now()));
      click(a, menu, "menu");
      return advance(a);
    },
    step(owner, id) {
      if (!matches(owner) || !active || active.cmd.id !== id) return { ok: false, indeterminate: true, error: "chat or command changed" };
      return advance(active);
    }
  };
})();
