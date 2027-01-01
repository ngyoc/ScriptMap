/* ScriptMap 独立カンペウインドウ専用レンダラー */
(() => {
  "use strict";

  const CHECK_ICON = `<svg class="ico-sm" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M3.5 8.5l3 3 6-6.5" /></svg>`;

  let latestState = null;
  let timerTick = null;
  let lastTimerLabel = "";
  let lastCueAgeText = "";
  let lastCurrentCardId = null;
  let lastRenderedContentSig = "";
  const brightnessCtrl = {
    isDragging: false,
    lastInputAt: 0,
    debounceTimer: null,
  };

  function isBrightnessInputLocked() {
    const brightRange = document.getElementById("prompter-brightness-range");
    if (brightnessCtrl.isDragging) return true;
    if ((Date.now() - brightnessCtrl.lastInputAt) < 350) return true;
    if (brightRange && document.activeElement === brightRange && brightnessCtrl.debounceTimer !== null) return true;
    return false;
  }

  function applyBrightnessVisual(val) {
    const clamped = Math.max(50, Math.min(100, Math.round(Number(val) || 100)));
    const surface = document.getElementById("prompter-surface");
    if (surface) {
      surface.dataset.prompterBrightness = String(clamped);
      surface.style.setProperty("--prompter-brightness", String((clamped / 100).toFixed(2)));
    }
    const lbl = document.getElementById("prompter-brightness-label");
    const nextTxt = `${clamped}%`;
    if (lbl && lbl.textContent !== nextTxt) lbl.textContent = nextTxt;
  }

  function escapeHtml(str) {
    return String(str ?? "")
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;");
  }

  /// カンペ見出しで短い丸括弧塊（例：（深掘り））が行末で途中分断されないよう保護する
  function formatPrompterHeadingHtml(title) {
    const escaped = escapeHtml(title || "");
    return escaped.replace(/（[^（）]{1,10}）|\([^()]{1,10}\)/g, (m) => `<span class="nowrap-paren">${m}</span>`);
  }

  function formatTime(sec) {
    const neg = sec < 0;
    const abs = Math.abs(Math.floor(sec));
    const h = Math.floor(abs / 3600);
    const m = Math.floor((abs % 3600) / 60);
    const s = abs % 60;
    const body = h > 0
      ? `${h}:${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`
      : `${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`;
    return neg ? `-${body}` : body;
  }

  function formatRelativeAge(ageSec) {
    const s = Math.max(0, Math.floor(Number(ageSec || 0)));
    if (s < 10) return "たった今";
    if (s < 60) return `${s}秒前`;
    const m = Math.floor(s / 60);
    const rem = s % 60;
    return rem === 0 ? `${m}分前` : `${m}分${rem}秒前`;
  }

  function isCueExpired(cue, prefs) {
    if (!cue) return true;
    const limitSec = Number((prefs && prefs.cueBannerSec) || 0);
    if (limitSec <= 0 || !cue.createdAtMs) return false;
    return (Date.now() - cue.createdAtMs) >= limitSec * 1000;
  }

  function ensureCurrentCardVisible(container) {
    if (!container) return;
    const cur = container.querySelector(".prompter-item.is-current");
    if (!cur) return;
    const cRect = container.getBoundingClientRect();
    const r = cur.getBoundingClientRect();
    const margin = 24;
    if (r.top < cRect.top + margin || r.bottom > cRect.bottom - margin) {
      cur.scrollIntoView({ block: "center", behavior: "auto" });
    }
  }

  function sendAction(action, extra = {}) {
    if (window.ScriptMapBridge && window.ScriptMapBridge.isTauri) {
      window.ScriptMapBridge.invoke("prompterAction", { action, ...extra }).catch(() => {});
      return;
    }
    if (window.webkit && window.webkit.messageHandlers && window.webkit.messageHandlers.scriptMapPrompter) {
      window.webkit.messageHandlers.scriptMapPrompter.postMessage({ action, ...extra });
    }
  }

  function computeElapsedSec() {
    if (!latestState || !latestState.timer) return 0;
    const t = latestState.timer;
    let total = Number(t.accumulatedSec || 0);
    if (t.running && t.startedAtMs) {
      total += Math.max(0, (Date.now() - t.startedAtMs) / 1000);
    }
    return total;
  }

  function updateTimerDisplay() {
    const btn = document.getElementById("prompter-timer-btn");
    if (!btn || !latestState) return;
    const p = latestState.prefs || {};
    if (p.showTimer === false) {
      btn.classList.add("hidden");
      return;
    }
    btn.classList.remove("hidden");
    const elapsed = computeElapsedSec();
    const targetMin = Number(p.targetDurationMin || 0);
    const targetSec = targetMin * 60;
    const mode = p.timerMode || "elapsed";

    let label = "";
    let isOver = false;
    if (targetSec > 0 && mode === "remaining") {
      const rem = targetSec - elapsed;
      isOver = rem < 0;
      label = `残り ${formatTime(rem)} / 目標 ${formatTime(targetSec)}`;
    } else if (targetSec > 0) {
      isOver = elapsed > targetSec;
      label = `経過 ${formatTime(elapsed)} / 目標 ${formatTime(targetSec)}`;
    } else {
      label = `経過 ${formatTime(elapsed)}`;
    }
    if (lastTimerLabel !== label) {
      lastTimerLabel = label;
      btn.textContent = label;
    }
    btn.classList.toggle("is-over", isOver);

    // 瞬間カンペの経過時間と自動非表示（cueBannerSec）を更新
    const cueBanner = document.getElementById("prompter-cue-banner");
    if (latestState.cue && !isCueExpired(latestState.cue, p)) {
      if (cueBanner) cueBanner.classList.remove("hidden");
      const ageEl = document.getElementById("prompter-cue-age");
      if (ageEl && latestState.cue.createdAtMs) {
        const ageSec = Math.max(0, Math.floor((Date.now() - latestState.cue.createdAtMs) / 1000));
        const ageText = formatRelativeAge(ageSec);
        if (lastCueAgeText !== ageText) {
          lastCueAgeText = ageText;
          ageEl.textContent = ageText;
        }
      }
    } else if (cueBanner) {
      cueBanner.classList.add("hidden");
    }
  }

  function needsPeriodicTimerTick() {
    if (!latestState || document.hidden) return false;
    const p = latestState.prefs || {};
    const timerRunning = Boolean(p.showTimer !== false && latestState.timer && latestState.timer.running);
    const hasActiveCue = Boolean(latestState.cue && !isCueExpired(latestState.cue, p));
    return timerRunning || hasActiveCue;
  }

  function syncTimerTickLifecycle() {
    if (needsPeriodicTimerTick()) {
      if (timerTick === null) {
        timerTick = setInterval(() => {
          if (!needsPeriodicTimerTick()) {
            stopTimerTick();
            return;
          }
          updateTimerDisplay();
        }, 1000);
      }
    } else {
      stopTimerTick();
    }
  }

  function stopTimerTick() {
    if (timerTick !== null) {
      clearInterval(timerTick);
      timerTick = null;
    }
  }

  function render() {
    if (!latestState) return;
    const p = latestState.prefs || {};
    const surface = document.getElementById("prompter-surface");
    const scale = Math.max(0.8, Math.min(2.5, Number(p.fontScale || 1.0)));
    const colorTheme = ["studio-dark", "studio-amber", "studio-green"].includes(p.colorTheme)
      ? p.colorTheme
      : "studio-dark";
    const brightness = Math.max(50, Math.min(100, Math.round(Number(p.brightness ?? 100))));
    const brightnessLocked = isBrightnessInputLocked();
    surface.dataset.prompterTheme = colorTheme;
    document.body.dataset.prompterTheme = colorTheme;
    surface.style.setProperty("--prompter-scale", String(scale));
    surface.classList.toggle("mirror-horizontal", p.mirror === "horizontal");
    surface.classList.toggle("mirror-vertical", p.mirror === "vertical");

    // 輝度スライダー操作中・クールダウン中は非同期エコーバックによる古い値への巻き戻しを完全遮断
    if (!brightnessLocked) {
      applyBrightnessVisual(brightness);
      const brightRange = document.getElementById("prompter-brightness-range");
      if (brightRange && brightRange.value !== String(brightness)) {
        brightRange.value = String(brightness);
      }
    }

    document.querySelectorAll("#prompter-theme-seg [data-prompter-theme-btn]").forEach((btn) => {
      btn.classList.toggle("active", btn.dataset.prompterThemeBtn === colorTheme);
    });

    document.getElementById("prompter-title").textContent = latestState.title || "ScriptMap";
    document.getElementById("prompter-font-label").textContent = `${Math.round(scale * 100)}%`;

    const mirrorBtn = document.getElementById("btn-prompter-mirror");
    mirrorBtn.classList.toggle("active", p.mirror && p.mirror !== "none");
    mirrorBtn.textContent = p.mirror === "horizontal" ? "左右反転" : p.mirror === "vertical" ? "上下反転" : "反転なし";

    const detailsBtn = document.getElementById("btn-prompter-details");
    if (detailsBtn) {
      const showDet = p.showDetails !== false;
      detailsBtn.classList.toggle("active", showDet);
      detailsBtn.textContent = showDet ? "本文: 表示" : "本文: 非表示";
    }

    const spokenBtn = document.getElementById("btn-prompter-spoken-mode");
    spokenBtn.textContent = p.spokenItems === "hide" ? "済: 隠す" : "済: 薄く";

    const counts = latestState.counts || { cue: 0, todo: 0, spoken: 0 };
    document.getElementById("prompter-stat-extra").textContent = `カンペ ${counts.cue}`;
    document.getElementById("prompter-stat-todo").textContent = `まだ ${counts.todo}`;
    document.getElementById("prompter-stat-spoken").textContent = `済 ${counts.spoken}`;

    // 瞬間カンペ帯（cueBannerSec 超過時は非表示）
    const cueBanner = document.getElementById("prompter-cue-banner");
    if (latestState.cue && !isCueExpired(latestState.cue, p)) {
      cueBanner.classList.remove("hidden");
      document.getElementById("prompter-cue-title").textContent = latestState.cue.title || "";
      const detailEl = document.getElementById("prompter-cue-detail");
      if (latestState.cue.detail && p.showDetails !== false) {
        detailEl.textContent = latestState.cue.detail;
        detailEl.classList.remove("hidden");
      } else {
        detailEl.classList.add("hidden");
      }
    } else {
      cueBanner.classList.add("hidden");
    }

    const items = Array.isArray(latestState.items) ? latestState.items : [];
    const curItem = items.find((it) => Boolean(it.isCurrent));
    const curCardId = curItem ? String(curItem.id || "") : null;

    // 輝度・配色・文字サイズ・反転のみの変更時はカード一覧 DOM を一切破棄・再構築しない
    const contentSig = JSON.stringify({
      items,
      layout: p.layout || "split",
      spokenItems: p.spokenItems || "dim",
      showDetails: p.showDetails !== false,
    });

    const grid = document.getElementById("prompter-grid");
    grid.classList.toggle("layout-next-only", p.layout === "nextOnly");
    document.getElementById("prompter-todo-heading").textContent = `まだの話題（${counts.todo}件）`;

    if (contentSig !== lastRenderedContentSig) {
      lastRenderedContentSig = contentSig;
      const extraItems = items.filter((it) => it.kind === "cue");
      const mainItems = items.filter((it) => it.kind === "todo" || (it.kind === "spoken" && p.spokenItems !== "hide"));

      const renderCard = (it, isExtra) => {
        const isSpoken = it.kind === "spoken";
        const isCurrent = Boolean(it.isCurrent);
        const isNested = Number(it.depth || 0) > 0;
        const showDetail = p.showDetails !== false && it.detail;
        return `
          <article class="prompter-item ${isExtra ? "is-extra" : ""} ${isSpoken ? "is-spoken" : ""} ${isCurrent ? "is-current" : ""} ${isNested ? "is-nested" : ""}" data-item-id="${escapeHtml(it.id)}">
            <div class="prompter-item-body">
              ${isCurrent ? `<span class="prompter-current-tag">いま</span>` : ""}
              <h3 class="prompter-item-title">${formatPrompterHeadingHtml(it.title)}</h3>
              ${showDetail ? `<p class="prompter-item-detail">${escapeHtml(it.detail)}</p>` : ""}
            </div>
            ${isSpoken || it.isTopic === false ? "" : `
              <button type="button" class="prompter-done-btn" data-done-sb="${escapeHtml(it.scriptBlockId || "")}" data-done-mn="${escapeHtml(it.mindNodeId || "")}">
                ${CHECK_ICON}<span>済</span>
              </button>
            `}
          </article>
        `;
      };

      const extraEl = document.getElementById("prompter-extra-list");
      extraEl.innerHTML = extraItems.length === 0
        ? `<div class="prompter-empty">送ったカンペはありません</div>`
        : extraItems.map((it) => renderCard(it, true)).join("");

      const todoEl = document.getElementById("prompter-todo-list");
      const listToShow = p.layout === "nextOnly" ? mainItems.filter((it) => it.kind === "todo").slice(0, 4) : mainItems;
      todoEl.innerHTML = listToShow.length === 0
        ? `<div class="prompter-empty all-done">予定していた話題はすべて済です</div>`
        : listToShow.map((it) => renderCard(it, false)).join("");
    }

    updateTimerDisplay();
    syncTimerTickLifecycle();
    // 「いま」カードが別項目へ実際に切り替わった時（または初回描画時）のみスクロール追従し、ユーザー手動スクロールを阻害しない
    if (curCardId && curCardId !== lastCurrentCardId) {
      lastCurrentCardId = curCardId;
      ensureCurrentCardVisible(document.querySelector(".prompter-body"));
    } else if (!curCardId) {
      lastCurrentCardId = null;
    }
  }

  window.__prompterUpdate = function (state) {
    latestState = state;
    render();
  };
  window.__prompterGetState = function () {
    return latestState;
  };

  // ヘッダー空白ドラッグでウインドウ移動
  document.getElementById("prompter-header").addEventListener("mousedown", (e) => {
    if (e.button !== 0 || e.target.closest("button, input, label")) return;
    sendAction("startWindowDrag");
  });

  document.getElementById("prompter-theme-seg")?.addEventListener("click", (e) => {
    const btn = e.target.closest("[data-prompter-theme-btn]");
    if (!btn) return;
    sendAction("setColorTheme", { colorTheme: btn.dataset.prompterThemeBtn });
  });
  const brightRangeEl = document.getElementById("prompter-brightness-range");
  if (brightRangeEl) {
    const startDrag = () => { brightnessCtrl.isDragging = true; };
    const endDrag = () => { brightnessCtrl.isDragging = false; };
    brightRangeEl.addEventListener("pointerdown", startDrag);
    brightRangeEl.addEventListener("mousedown", startDrag);
    window.addEventListener("pointerup", endDrag);
    window.addEventListener("mouseup", endDrag);
    window.addEventListener("pointercancel", endDrag);
    window.addEventListener("blur", endDrag);

    // スライダー上の誤トラックパッド慣性ホイールによる値暴走を防止
    brightRangeEl.addEventListener("wheel", (e) => {
      e.preventDefault();
      e.stopPropagation();
    }, { passive: false });

    brightRangeEl.addEventListener("input", (e) => {
      const val = Math.max(50, Math.min(100, Math.round(Number(e.target.value) || 100)));
      brightnessCtrl.lastInputAt = Date.now();
      applyBrightnessVisual(val);
      clearTimeout(brightnessCtrl.debounceTimer);
      brightnessCtrl.debounceTimer = setTimeout(() => {
        brightnessCtrl.debounceTimer = null;
        sendAction("setBrightness", { brightness: val });
      }, 150);
    });

    brightRangeEl.addEventListener("change", (e) => {
      const val = Math.max(50, Math.min(100, Math.round(Number(e.target.value) || 100)));
      brightnessCtrl.isDragging = false;
      brightnessCtrl.lastInputAt = Date.now();
      applyBrightnessVisual(val);
      clearTimeout(brightnessCtrl.debounceTimer);
      brightnessCtrl.debounceTimer = null;
      sendAction("setBrightness", { brightness: val });
    });
  }

  document.getElementById("prompter-timer-btn").addEventListener("click", () => sendAction("toggleTimerMode"));
  document.getElementById("btn-prompter-font-down").addEventListener("click", () => sendAction("adjustFont", { delta: -0.1 }));
  document.getElementById("btn-prompter-font-up").addEventListener("click", () => sendAction("adjustFont", { delta: 0.1 }));
  document.getElementById("btn-prompter-mirror").addEventListener("click", () => sendAction("cycleMirror"));
  document.getElementById("btn-prompter-details")?.addEventListener("click", () => sendAction("toggleDetails"));
  document.getElementById("btn-prompter-spoken-mode").addEventListener("click", () => sendAction("toggleSpokenMode"));
  document.getElementById("btn-cue-done").addEventListener("click", () => {
    if (latestState && latestState.cue) {
      sendAction("markDone", { scriptBlockId: latestState.cue.scriptBlockId || "" });
    }
  });
  document.getElementById("btn-cue-dismiss").addEventListener("click", () => sendAction("dismissCue"));

  document.getElementById("prompter-surface").addEventListener("click", (e) => {
    const btn = e.target.closest("button[data-done-sb]");
    if (!btn) return;
    sendAction("markDone", { scriptBlockId: btn.dataset.doneSb || "", mindNodeId: btn.dataset.doneMn || "" });
  });

  // 独立カンペ専用1キー操作
  window.addEventListener("keydown", (e) => {
    if (e.isComposing || e.keyCode === 229) return;
    if (e.metaKey || e.ctrlKey) {
      if (e.key === "=" || e.key === "+") { e.preventDefault(); sendAction("adjustFont", { delta: 0.1 }); }
      else if (e.key === "-") { e.preventDefault(); sendAction("adjustFont", { delta: -0.1 }); }
      else if (e.key === "0") { e.preventDefault(); sendAction("resetFont"); }
      return;
    }
    if (e.code === "ArrowDown") { e.preventDefault(); sendAction("navNext"); }
    else if (e.code === "ArrowUp") { e.preventDefault(); sendAction("navPrev"); }
    else if (e.code === "KeyD" || e.code === "Enter") { e.preventDefault(); sendAction("doneNext"); }
    else if (e.code === "KeyR") { e.preventDefault(); sendAction(e.shiftKey ? "toggleMirrorVertical" : "toggleMirrorHorizontal"); }
    else if (e.code === "KeyB") { e.preventDefault(); sendAction("toggleDetails"); }
    else if (e.code === "KeyH") { e.preventDefault(); sendAction("toggleSpokenMode"); }
    else if (e.code === "KeyT") { e.preventDefault(); sendAction("toggleTimerMode"); }
    else if (e.code === "KeyC") { e.preventDefault(); sendAction("dismissCue"); }
  });

  document.addEventListener("visibilitychange", () => {
    if (document.hidden) {
      stopTimerTick();
    } else {
      updateTimerDisplay();
      syncTimerTickLifecycle();
    }
  });
  window.addEventListener("beforeunload", stopTimerTick);

  // 起動時にメイン窓からキャッシュ済みの最新カンペ状態を取得して即描画
  if (window.ScriptMapBridge && window.ScriptMapBridge.isTauri) {
    window.ScriptMapBridge.invoke("getLatestPrompterState")
      .then((res) => {
        if (res && res.state) {
          latestState = res.state;
          render();
        }
      })
      .catch(() => {});
  }
})();
