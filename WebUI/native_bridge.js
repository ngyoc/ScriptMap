/* ScriptMap v3.0 — クロスプラットフォーム ネイティブブリッジ（Tauri v2 / 単体ブラウザ自動フォールバック） */
(() => {
  "use strict";

  function detectPlatform() {
    if (typeof window.__scriptMapPlatform === "string" && window.__scriptMapPlatform) {
      return window.__scriptMapPlatform;
    }
    const nav = (navigator.userAgentData && navigator.userAgentData.platform)
      || navigator.platform
      || navigator.userAgent
      || "";
    const low = String(nav).toLowerCase();
    if (low.includes("mac")) return "macos";
    if (low.includes("win")) return "windows";
    return "linux";
  }

  function hasTauriRuntime() {
    return Boolean(
      (window.__TAURI__ && window.__TAURI__.core && typeof window.__TAURI__.core.invoke === "function")
      || (window.__TAURI_INTERNALS__ && typeof window.__TAURI_INTERNALS__.invoke === "function")
    );
  }

  function tauriInvoke(cmd, args) {
    if (window.__TAURI__ && window.__TAURI__.core && typeof window.__TAURI__.core.invoke === "function") {
      return window.__TAURI__.core.invoke(cmd, args);
    }
    if (window.__TAURI_INTERNALS__ && typeof window.__TAURI_INTERNALS__.invoke === "function") {
      return window.__TAURI_INTERNALS__.invoke(cmd, args);
    }
    return Promise.reject(new Error("NOT_NATIVE"));
  }

  const platform = detectPlatform();
  const isMac = platform === "macos";
  const isWindows = platform === "windows";
  const isTauri = hasTauriRuntime();
  const isLegacyWebKit = Boolean(
    window.webkit && window.webkit.messageHandlers && window.webkit.messageHandlers.scriptMap
  );
  const isNative = isTauri || isLegacyWebKit;

  if (isNative) {
    document.documentElement.classList.add(isMac ? "native-mac" : "native-desktop");
    if (isWindows) document.documentElement.classList.add("native-windows");
  }
  document.documentElement.dataset.platform = platform;

  /**
   * 正規化コンボ（例: "alt+cmd+l"）を OS 別の標準表記に変換
   * macOS: ⌥⌘L / Windows: Ctrl+Alt+L
   */
  function formatCombo(combo) {
    if (!combo) return "";
    const parts = String(combo).split("+").filter(Boolean);
    if (isMac) {
      const macMap = {
        ctrl: "⌃",
        alt: "⌥",
        shift: "⇧",
        cmd: "⌘",
        return: "↩",
        tab: "⇥",
        backspace: "⌫",
        delete: "⌦",
        esc: "⎋",
        space: "Space",
        up: "↑",
        down: "↓",
        left: "←",
        right: "→",
      };
      return parts.map((p) => macMap[p] || p.toUpperCase()).join("");
    }
    // Windows / Linux: Ctrl / Alt / Shift / Backspace / Enter へ統一
    const winMap = {
      ctrl: "Ctrl",
      alt: "Alt",
      shift: "Shift",
      cmd: "Ctrl",
      return: "Enter",
      tab: "Tab",
      backspace: "Backspace",
      delete: "Del",
      esc: "Esc",
      space: "Space",
      up: "↑",
      down: "↓",
      left: "←",
      right: "→",
    };
    const modOrder = { Ctrl: 0, Alt: 1, Shift: 2 };
    const mods = [];
    const keys = [];
    for (const p of parts) {
      const lbl = winMap[p] || p.toUpperCase();
      if (Object.prototype.hasOwnProperty.call(modOrder, lbl)) {
        if (!mods.includes(lbl)) mods.push(lbl);
      } else if (!keys.includes(lbl)) {
        keys.push(lbl);
      }
    }
    mods.sort((a, b) => modOrder[a] - modOrder[b]);
    return [...mods, ...keys].join("+");
  }

  /**
   * macOS 記号が含まれるテキスト（ツールチップ・ラベル等）を Windows 向けに自動変換
   */
  function adaptShortcutText(text) {
    if (isMac || !text) return String(text || "");
    return String(text)
      .replace(/⌃⌘/g, "Ctrl+Alt+")
      .replace(/⌥⌘/g, "Ctrl+Alt+")
      .replace(/⇧⌘/g, "Ctrl+Shift+")
      .replace(/⌥⇧/g, "Alt+Shift+")
      .replace(/⌘/g, "Ctrl+")
      .replace(/⌥/g, "Alt+")
      .replace(/⇧/g, "Shift+")
      .replace(/⌃/g, "Ctrl+")
      .replace(/⌫/g, "Backspace")
      .replace(/⌦/g, "Del")
      .replace(/↩/g, "Enter")
      .replace(/⇥/g, "Tab")
      .replace(/⎋/g, "Esc");
  }

  function adaptDomShortcuts(root) {
    if (isMac) return;
    const container = root || document;
    const titled = container.querySelectorAll("[title]");
    for (const el of titled) {
      const orig = el.getAttribute("title");
      if (orig && /[⌘⌥⇧⌃⌫⌦↩⇥⎋]/.test(orig)) {
        el.setAttribute("title", adaptShortcutText(orig));
      }
    }
    const kbds = container.querySelectorAll("kbd, .shortcut-kbd");
    for (const el of kbds) {
      if (el.textContent && /[⌘⌥⇧⌃⌫⌦↩⇥⎋]/.test(el.textContent)) {
        el.textContent = adaptShortcutText(el.textContent);
      }
    }
  }

  /**
   * Rust (Tauri v2) バックエンドへアクションを送信
   */
  async function invoke(action, payload = {}) {
    if (isTauri) {
      const resp = await tauriInvoke("scriptmap_invoke", { action, payload });
      if (resp && resp.ok === false) {
        throw new Error(resp.error || "ネイティブ処理エラー");
      }
      return resp;
    }
    throw new Error("NOT_NATIVE");
  }

  window.ScriptMapBridge = {
    platform,
    isMac,
    isWindows,
    isTauri,
    isNative,
    invoke,
    formatCombo,
    adaptShortcutText,
    adaptDomShortcuts,
  };

  if (!isMac) {
    if (document.readyState === "loading") {
      document.addEventListener("DOMContentLoaded", () => adaptDomShortcuts(document));
    } else {
      adaptDomShortcuts(document);
    }
  }
})();
