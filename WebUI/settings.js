/* ScriptMap クロスプラットフォーム 6タブ設定ウインドウ（Mac / Windows 共通） */
(() => {
  "use strict";

  const Bridge = window.ScriptMapBridge;

  let currentPrefs = null;
  let commandCatalog = [];
  let whisperModels = [];
  let downloadingModels = new Set();
  let isMicTesting = false;
  let editingTemplateId = null;
  let editingProfileId = null;

  const ASSIGNABLE_COMBOS = [
    { label: "割り当てなし", combo: "" },
    { combo: "cmd+e" },
    { combo: "alt+cmd+e" },
    { combo: "cmd+j" },
    { combo: "cmd+k" },
    { combo: "cmd+r" },
    { combo: "shift+cmd+r" },
    { combo: "alt+cmd+r" },
    { combo: "shift+cmd+p" },
    { combo: "alt+cmd+p" },
    { combo: "alt+cmd+a" },
    { combo: "alt+cmd+f" },
    { combo: "alt+cmd+l" },
    { combo: "shift+cmd+n" },
    { combo: "alt+shift+d" },
    { combo: "alt+cmd+1" },
    { combo: "alt+cmd+2" },
    { combo: "alt+cmd+3" },
    { combo: "alt+." },
    { combo: "alt+shift+." },
    { combo: "d" },
    { combo: "n" },
    { combo: "p" },
    { combo: "e" },
    { combo: "m" },
    { combo: "l" },
    { combo: "f" },
    { combo: "c" },
    { combo: "g" },
    { combo: "v" },
    { combo: "f2" },
  ];

  function escapeHtml(str) {
    return String(str ?? "")
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;");
  }

  function formatCombo(combo) {
    if (!combo) return "なし";
    return Bridge ? Bridge.formatCombo(combo) : combo;
  }

  function applyTheme(mode) {
    if (mode === "light" || mode === "dark") {
      document.documentElement.dataset.theme = mode;
    } else {
      const dark = window.matchMedia && window.matchMedia("(prefers-color-scheme: dark)").matches;
      document.documentElement.dataset.theme = dark ? "dark" : "light";
    }
  }

  function selectTab(tabId) {
    const target = tabId || "general";
    document.querySelectorAll(".settings-nav-btn").forEach((btn) => {
      const active = btn.dataset.tab === target;
      btn.classList.toggle("active", active);
      btn.setAttribute("aria-selected", active ? "true" : "false");
    });
    document.querySelectorAll(".settings-pane").forEach((pane) => {
      pane.classList.toggle("active", pane.dataset.pane === target);
    });
    if (target === "transcription") {
      refreshInputDevices();
      refreshWhisperModels();
    } else if (isMicTesting) {
      stopMicTest();
    }
    if (target === "prompter") {
      refreshMonitors();
    }
    if (target === "shortcuts") {
      renderShortcuts();
    }
  }

  async function patchPrefs(patch) {
    if (!Bridge || !Bridge.isNative) return;
    try {
      const res = await Bridge.invoke("updatePrefs", { patch });
      if (res && res.prefs) {
        currentPrefs = res.prefs;
        renderPrefs();
      }
    } catch (e) {
      console.error("設定保存エラー:", e);
    }
  }

  function setSegmentedValue(containerId, value) {
    const el = document.getElementById(containerId);
    if (!el) return;
    el.querySelectorAll(".seg-btn").forEach((btn) => {
      btn.classList.toggle("active", String(btn.dataset.val) === String(value));
    });
  }

  function bindSegmented(containerId, onSelect) {
    const el = document.getElementById(containerId);
    if (!el) return;
    el.addEventListener("click", (e) => {
      const btn = e.target.closest(".seg-btn");
      if (!btn) return;
      onSelect(btn.dataset.val);
    });
  }

  function renderPrefs() {
    if (!currentPrefs) return;
    const p = currentPrefs;
    applyTheme(p.general.themeMode);

    // 1. 一般
    setSegmentedValue("pref-theme-mode", p.general.themeMode);
    document.getElementById("pref-launch-action").value = p.general.launchAction || "lastProject";
    document.getElementById("pref-show-script").checked = Boolean(p.general.showScriptSidebar);
    document.getElementById("pref-show-transcript").checked = Boolean(p.general.showTranscriptPane);
    document.getElementById("pref-restore-viewport").checked = Boolean(p.general.restoreViewport);
    document.getElementById("pref-confirm-delete").checked = Boolean(p.general.confirmDeleteWithChildren);
    document.getElementById("pref-daily-backup").checked = Boolean(p.general.dailyBackup);
    document.getElementById("pref-debug-mode").checked = Boolean(p.general.debugMode);
    renderProjectTemplatesManager();

    // 2. AI・URLと要約
    const aiPrefs = p.ai || {};
    setSegmentedValue("pref-url-fetch-permission", aiPrefs.urlFetchPermission || "ask");
    renderOutputProfilesManager();
    const globalRuleEl = document.getElementById("pref-custom-global-rule");
    if (globalRuleEl && document.activeElement !== globalRuleEl) {
      globalRuleEl.value = aiPrefs.customGlobalRule || "";
    }

    const aiOn = Boolean(p.drop.aiEnabled);
    document.getElementById("pref-ai-enabled").checked = aiOn;
    document.getElementById("ai-drop-suboptions").classList.toggle("hidden", !aiOn);
    document.getElementById("ai-engine-section").classList.toggle("hidden", !aiOn);
    document.getElementById("pref-drop-default-mode").value = p.drop.defaultMode || "raw";
    setSegmentedValue("pref-invert-modifier", p.drop.invertModifier || "option");
    document.getElementById("pref-show-toolbar-toggle").checked = Boolean(p.drop.showToolbarToggle);
    document.getElementById("pref-keep-raw-quote").checked = Boolean(p.drop.keepRawQuote);
    document.getElementById("pref-parent-target").value = p.drop.parentTarget || "selected";
    document.getElementById("pref-blank-target").value = p.drop.blankTarget || "currentOrRoot";

    const eng = p.summary.engine || "claude-sonnet";
    document.getElementById("pref-summary-engine").value = eng;
    document.getElementById("row-anthropic-key").classList.toggle("hidden", eng !== "anthropic-api");
    document.getElementById("row-openai-key").classList.toggle("hidden", eng !== "openai-api");
    document.getElementById("row-api-model").classList.toggle("hidden", eng !== "anthropic-api" && eng !== "openai-api");
    const ak = document.getElementById("pref-anthropic-key");
    if (document.activeElement !== ak) ak.value = p.summary.anthropicApiKey || "";
    const ok = document.getElementById("pref-openai-key");
    if (document.activeElement !== ok) ok.value = p.summary.openaiApiKey || "";
    const am = document.getElementById("pref-api-model");
    if (document.activeElement !== am) am.value = p.summary.apiModel || "";

    setSegmentedValue("pref-summary-max-chars", String(p.summary.maxChars || 25));
    setSegmentedValue("pref-summary-style", p.summary.style || "headline");
    const ci = document.getElementById("pref-custom-instruction");
    if (document.activeElement !== ci) ci.value = p.summary.customInstruction || "";
    document.getElementById("pref-timeout-sec").value = String(p.summary.timeoutSec || 15);
    document.getElementById("val-timeout-sec").textContent = `${p.summary.timeoutSec || 15} 秒`;
    document.getElementById("pref-fallback-local").checked = Boolean(p.summary.fallbackToLocal);

    // 2b. AI マインドマップ操作ハーネス
    const aiEngSel = document.getElementById("pref-ai-agent-engine");
    if (aiEngSel) {
      const engVal = aiPrefs.agentEngine && aiPrefs.agentEngine !== "local" ? aiPrefs.agentEngine : "auto";
      aiEngSel.value = engVal;
    }
    const claudeModelSel = document.getElementById("pref-ai-claude-model");
    const claudeModelCustomRow = document.getElementById("row-ai-claude-model-custom");
    const claudeModelCustomInp = document.getElementById("pref-ai-claude-model-custom");
    if (claudeModelSel) {
      const cmVal = (aiPrefs.claudeModel || "sonnet").trim() || "sonnet";
      const isPreset = ["sonnet", "opus", "haiku", "fable", "cli-default"].includes(cmVal);
      claudeModelSel.value = isPreset ? cmVal : "__custom__";
      if (claudeModelCustomRow) claudeModelCustomRow.classList.toggle("hidden", isPreset);
      if (claudeModelCustomInp && document.activeElement !== claudeModelCustomInp) {
        claudeModelCustomInp.value = isPreset ? "" : cmVal;
      }
    }
    const claudeEffSel = document.getElementById("pref-ai-claude-effort");
    if (claudeEffSel) {
      const ceVal = ["cli-default", "low", "medium", "high", "xhigh", "max"].includes(aiPrefs.claudeEffort)
        ? aiPrefs.claudeEffort
        : "medium";
      claudeEffSel.value = ceVal;
    }
    const codexModelInp = document.getElementById("pref-ai-codex-model");
    if (codexModelInp && document.activeElement !== codexModelInp) {
      const xmVal = (aiPrefs.codexModel || "cli-default").trim();
      codexModelInp.value = xmVal === "cli-default" ? "" : xmVal;
    }
    const codexEffSel = document.getElementById("pref-ai-codex-effort");
    if (codexEffSel) {
      const xeVal = ["cli-default", "low", "medium", "high", "xhigh"].includes(aiPrefs.codexEffort)
        ? aiPrefs.codexEffort
        : "cli-default";
      codexEffSel.value = xeVal;
    }
    const anthModelInp = document.getElementById("pref-ai-anthropic-model");
    if (anthModelInp && document.activeElement !== anthModelInp) {
      anthModelInp.value = aiPrefs.anthropicModel || "";
    }
    const openaiModelInp = document.getElementById("pref-ai-openai-model");
    if (openaiModelInp && document.activeElement !== openaiModelInp) {
      openaiModelInp.value = aiPrefs.openaiModel || "";
    }
    const gk = document.getElementById("pref-gemini-key");
    if (gk && document.activeElement !== gk) gk.value = aiPrefs.geminiApiKey || "";
    const gm = document.getElementById("pref-gemini-model");
    if (gm && document.activeElement !== gm) gm.value = aiPrefs.geminiModel || "";

    // 3. 文字起こし
    const devSel = document.getElementById("pref-input-device");
    devSel.value = p.transcription.inputDeviceUID || "__system_default__";
    setSegmentedValue("pref-recording-mode", p.transcription.recordingMode || "mic");
    const selfSpkEl = document.getElementById("pref-self-speaker-name");
    if (selfSpkEl && document.activeElement !== selfSpkEl) {
      selfSpkEl.value = p.transcription.selfSpeakerName || "自分";
    }
    const diarizeEl = document.getElementById("pref-diarize-speakers");
    if (diarizeEl) diarizeEl.checked = p.transcription.diarizeSpeakers !== false;
    setSegmentedValue("pref-diarize-sensitivity", p.transcription.diarizeSensitivity || "standard");
    const permRow = document.getElementById("row-system-audio-perm");
    if (permRow && Bridge && !Bridge.isMac) permRow.classList.add("hidden");
    setSegmentedValue("pref-vad-sensitivity", p.transcription.vadSensitivity || "standard");
    document.getElementById("pref-silence-sec").value = String(p.transcription.silenceSec ?? 0.7);
    document.getElementById("val-silence-sec").textContent = `${Number(p.transcription.silenceSec ?? 0.7).toFixed(1)} 秒`;
    document.getElementById("pref-max-chunk-sec").value = String(p.transcription.maxChunkSec || 8);
    document.getElementById("val-max-chunk-sec").textContent = `${p.transcription.maxChunkSec || 8} 秒`;
    document.getElementById("pref-remove-fillers").checked = p.transcription.removeFillers !== false;
    const fillerWordsEl = document.getElementById("pref-filler-words");
    if (fillerWordsEl && document.activeElement !== fillerWordsEl) {
      const fw = Array.isArray(p.transcription.fillerWords) ? p.transcription.fillerWords : [];
      fillerWordsEl.value = fw.join(", ");
    }
    const autoPlaceEl = document.getElementById("pref-auto-place-on-map");
    if (autoPlaceEl) autoPlaceEl.checked = Boolean(p.transcription.autoPlaceOnMap);
    document.getElementById("pref-tidy-transcript").checked = Boolean(p.transcription.tidyTranscript);
    const autoPlaceGranEl = document.getElementById("pref-auto-place-granularity");
    if (autoPlaceGranEl) autoPlaceGranEl.value = p.transcription.autoPlaceGranularity || "standard";
    document.getElementById("pref-auto-follow-mode").value = p.transcription.autoFollowMode || "auto";
    setSegmentedValue("pref-auto-follow-strictness", p.transcription.autoFollowStrictness || "standard");
    const appendSpokenEl = document.getElementById("pref-auto-follow-append-spoken-note");
    if (appendSpokenEl) appendSpokenEl.checked = Boolean(p.transcription.autoFollowAppendSpokenNote);
    document.getElementById("pref-unload-on-stop").checked = Boolean(p.transcription.unloadModelOnStop);
    renderWhisperModels();

    // 4. キャンバス
    document.getElementById("pref-wheel-mode").value = p.canvas.wheelMode || "xmind";
    document.getElementById("pref-blank-drag").value = p.canvas.blankDragAction || "marquee";
    document.getElementById("pref-hover-delay").value = String(p.canvas.hoverMenuDelayMs ?? 1000);
    setSegmentedValue("pref-minimap-mode", p.canvas.minimapMode || "auto");
    document.getElementById("pref-auto-layout").checked = Boolean(p.canvas.autoLayoutOnEdit);
    document.getElementById("pref-align-siblings").checked = Boolean(p.canvas.alignSiblingWidths);
    setSegmentedValue("pref-node-wrap", p.canvas.nodeWrapWidth || "normal");
    setSegmentedValue("pref-edge-style", p.canvas.edgeStyle || "elbow");
    setSegmentedValue("pref-spacing", p.canvas.spacing || "standard");
    document.getElementById("pref-show-grid").checked = Boolean(p.canvas.showGrid);
    setSegmentedValue("pref-note-mode", p.canvas.noteDisplayMode || "icon");
    document.getElementById("pref-animate-nav").checked = Boolean(p.canvas.animateNavigation);

    // 5. カンペ
    document.getElementById("pref-prompter-open-in").value = p.prompter.openIn || "overlay";
    document.getElementById("pref-prompter-screen").value = p.prompter.screenId || "__last_position__";
    document.getElementById("pref-prompter-top").checked = Boolean(p.prompter.alwaysOnTop);
    setSegmentedValue("pref-prompter-color-theme", p.prompter.colorTheme || "studio-dark");
    const brightness = Math.max(50, Math.min(100, Math.round(Number(p.prompter.brightness ?? 100))));
    const brightInput = document.getElementById("pref-prompter-brightness");
    if (brightInput) brightInput.value = String(brightness);
    const brightVal = document.getElementById("val-prompter-brightness");
    if (brightVal) brightVal.textContent = `${brightness}%`;
    const scale = Number(p.prompter.fontScale || 1.0);
    document.getElementById("pref-prompter-scale").value = String(scale);
    document.getElementById("val-prompter-scale").textContent = `${Math.round(scale * 100)}%`;
    setSegmentedValue("pref-prompter-mirror", p.prompter.mirror || "none");
    setSegmentedValue("pref-prompter-spoken", p.prompter.spokenItems || "dim");
    document.getElementById("pref-prompter-details").checked = Boolean(p.prompter.showDetails);
    setSegmentedValue("pref-prompter-layout", p.prompter.layout || "twoColumns");
    document.getElementById("pref-cue-banner-sec").value = String(p.prompter.cueBannerSec || 0);
    document.getElementById("pref-show-timer").checked = Boolean(p.prompter.showTimer);
    setSegmentedValue("pref-timer-mode", p.prompter.timerMode || "elapsed");
    const targetMin = Number(p.prompter.targetDurationMin || 0);
    document.getElementById("pref-target-min").value = String(targetMin);
    document.getElementById("val-target-min").textContent = targetMin === 0 ? "設定しない" : `${targetMin} 分`;
    document.getElementById("pref-open-prompter-on-rec").checked = Boolean(p.recording.openPrompterOnRecord);
    document.getElementById("pref-confirm-stop").checked = Boolean(p.recording.confirmStop);

    // 6. ショートカット
    setSegmentedValue("pref-shortcut-preset", p.shortcuts.preset || "standard");
    renderShortcuts();
  }

  async function refreshPlatformInfo() {
    if (!Bridge || !Bridge.isNative) return;
    try {
      const info = await Bridge.invoke("getPlatformInfo");
      if (info.dataDir) {
        document.getElementById("info-data-dir").textContent = info.dataDir;
      }
      const revealBtn = document.getElementById("btn-reveal-data-folder");
      if (revealBtn) {
        revealBtn.textContent = info.platform === "macos"
          ? "Finder で開く"
          : "エクスプローラーで開く";
      }
      const claudeEl = document.getElementById("info-claude-status");
      if (claudeEl) {
        claudeEl.textContent = info.claudeAvailable && info.claudePath
          ? `検出済み: ${info.claudePath}`
          : "未検出（API キー設定またはローカル圧縮エンジンで動作します）";
      }
      const aiEl = document.getElementById("info-ai-engines-status");
      const engInfo = info.aiEngines || null;
      if (aiEl) {
        const parts = [];
        parts.push(info.claudeAvailable ? `Claude CLI: ${info.claudePath || "利用可能"}` : "Claude CLI: 未検出");
        parts.push(info.codexAvailable ? `Codex CLI: ${info.codexPath || "利用可能"}` : "Codex CLI: 未検出");
        if (engInfo && engInfo.displayName) {
          parts.push(`現在の優先接続先: ${engInfo.displayName}`);
        }
        aiEl.textContent = parts.join(" / ");
      }
      if (engInfo) {
        const claudeDefM = engInfo.claudeCliDefaultModel || "";
        const claudeDefE = engInfo.claudeCliDefaultEffort || "";
        const codexDefM = engInfo.codexCliDefaultModel || "";
        const codexDefE = engInfo.codexCliDefaultEffort || "";

        const claudeOptDef = document.querySelector('#pref-ai-claude-model option[value="cli-default"]');
        if (claudeOptDef) {
          claudeOptDef.textContent = claudeDefM ? `CLI既定（${claudeDefM}）` : "CLI既定";
        }
        const claudeDesc = document.getElementById("desc-ai-claude-model");
        if (claudeDesc) {
          claudeDesc.textContent = claudeDefM
            ? `「CLI既定」を選ぶと ~/.claude/settings.json の既定モデル（${claudeDefM}）で実行します。`
            : "「CLI既定」を選ぶと ~/.claude/settings.json の既定モデルで実行します。";
        }
        const claudeEffOptDef = document.querySelector('#pref-ai-claude-effort option[value="cli-default"]');
        if (claudeEffOptDef) {
          claudeEffOptDef.textContent = claudeDefE ? `CLI既定（${claudeDefE}）` : "CLI既定";
        }
        const codexDesc = document.getElementById("desc-ai-codex-model");
        if (codexDesc) {
          codexDesc.textContent = codexDefM
            ? `空欄または「cli-default」時は ~/.codex/config.toml の既定モデル（${codexDefM}）で実行します。`
            : "空欄または「cli-default」時は ~/.codex/config.toml の既定モデルで実行します。";
        }
        const codexInp = document.getElementById("pref-ai-codex-model");
        if (codexInp) {
          codexInp.placeholder = codexDefM ? `CLI既定（${codexDefM}）` : "cli-default（CLI既定）";
        }
        const codexEffOptDef = document.querySelector('#pref-ai-codex-effort option[value="cli-default"]');
        if (codexEffOptDef) {
          codexEffOptDef.textContent = codexDefE ? `CLI既定（${codexDefE}）` : "CLI既定";
        }
      }
    } catch {}
  }

  async function refreshInputDevices() {
    if (!Bridge || !Bridge.isNative) return;
    try {
      const res = await Bridge.invoke("listInputDevices");
      const sel = document.getElementById("pref-input-device");
      const currentVal = (currentPrefs && currentPrefs.transcription.inputDeviceUID) || "__system_default__";
      const list = Array.isArray(res.devices) ? res.devices : [];
      sel.innerHTML = `<option value="__system_default__">システムの既定マイク</option>` + list.map((d) => {
        const label = d.isDefault ? `${d.name}（システム既定）` : d.name;
        return `<option value="${escapeHtml(d.uid)}">${escapeHtml(label)}</option>`;
      }).join("");
      sel.value = currentVal;
    } catch {}
  }

  async function refreshMonitors() {
    if (!Bridge || !Bridge.isNative) return;
    try {
      const res = await Bridge.invoke("listMonitors");
      const sel = document.getElementById("pref-prompter-screen");
      const currentVal = (currentPrefs && currentPrefs.prompter.screenId) || "__last_position__";
      const list = Array.isArray(res.monitors) ? res.monitors : [];
      sel.innerHTML = `<option value="__last_position__">前回の位置</option>` + list.map((m) =>
        `<option value="${escapeHtml(m.id)}">${escapeHtml(m.title)}</option>`
      ).join("");
      sel.value = currentVal;
    } catch {}
  }

  async function refreshWhisperModels() {
    if (!Bridge || !Bridge.isNative) return;
    try {
      const res = await Bridge.invoke("listWhisperModels");
      whisperModels = Array.isArray(res.models) ? res.models : [];
      renderWhisperModels();
    } catch {}
  }

  function renderProjectTemplatesManager() {
    if (!currentPrefs || !currentPrefs.general) return;
    const templates = Array.isArray(currentPrefs.general.projectTemplates) ? currentPrefs.general.projectTemplates : [];
    const defId = currentPrefs.general.defaultTemplateId || "blank";

    const sel = document.getElementById("pref-default-template");
    if (sel) {
      sel.innerHTML = templates.map((t) => (
        `<option value="${escapeHtml(t.id)}">${escapeHtml(t.name)}</option>`
      )).join("");
      sel.value = templates.some((t) => t.id === defId) ? defId : (templates[0] ? templates[0].id : "blank");
    }

    const listEl = document.getElementById("template-manager-list");
    if (!listEl) return;
    listEl.innerHTML = templates.map((t) => {
      const isDef = t.id === defId;
      return `
        <div class="model-row" data-template-row="${escapeHtml(t.id)}">
          <div class="model-info">
            <div class="model-title-line">
              <span class="model-name">${escapeHtml(t.name)}</span>
              <span class="model-size-tag">${t.builtIn ? "標準" : "カスタム"}</span>
              ${isDef ? `<span class="model-status-tag">既定</span>` : ""}
            </div>
            <div class="model-desc">${escapeHtml(t.description || "カスタム初期構成")}</div>
          </div>
          <div class="model-actions">
            ${isDef ? "" : `<button type="button" class="btn-secondary" data-set-default-tpl="${escapeHtml(t.id)}">既定にする</button>`}
            <button type="button" class="btn-secondary" data-edit-tpl="${escapeHtml(t.id)}">編集</button>
            ${t.builtIn ? "" : `<button type="button" class="btn-danger" data-del-tpl="${escapeHtml(t.id)}">削除</button>`}
          </div>
        </div>
      `;
    }).join("");
  }

  function openTemplateEditor(tplId = null) {
    if (!currentPrefs || !currentPrefs.general) return;
    const templates = Array.isArray(currentPrefs.general.projectTemplates) ? currentPrefs.general.projectTemplates : [];
    const existing = tplId ? templates.find((t) => t.id === tplId) : null;
    editingTemplateId = existing ? existing.id : "__new__";

    const box = document.getElementById("template-editor-box");
    const head = document.getElementById("template-editor-heading");
    const nameEl = document.getElementById("tpl-edit-name");
    const descEl = document.getElementById("tpl-edit-desc");
    const defTitleEl = document.getElementById("tpl-edit-default-title");
    const mdEl = document.getElementById("tpl-edit-markdown");
    if (!box || !nameEl) return;

    if (head) head.textContent = existing ? `テンプレートを編集：${existing.name}` : "新しいカスタムテンプレートを追加";
    nameEl.value = existing ? (existing.name || "") : "";
    if (descEl) descEl.value = existing ? (existing.description || "") : "";
    if (defTitleEl) defTitleEl.value = existing ? (existing.defaultTitle || "") : "";
    if (mdEl) mdEl.value = existing ? (existing.markdown || "") : "";
    box.classList.remove("hidden");
    nameEl.focus();
  }

  function closeTemplateEditor() {
    editingTemplateId = null;
    document.getElementById("template-editor-box")?.classList.add("hidden");
  }

  function saveTemplateFromEditor() {
    if (!currentPrefs || !currentPrefs.general || !editingTemplateId) return;
    const name = (document.getElementById("tpl-edit-name")?.value || "").trim();
    if (!name) return;
    const description = (document.getElementById("tpl-edit-desc")?.value || "").trim();
    const defaultTitle = (document.getElementById("tpl-edit-default-title")?.value || "").trim() || name;
    const markdown = document.getElementById("tpl-edit-markdown")?.value || "";

    const list = (currentPrefs.general.projectTemplates || []).map((t) => ({ ...t }));
    if (editingTemplateId === "__new__") {
      const newId = `tpl-custom-${Date.now().toString(36)}`;
      list.push({
        id: newId,
        name,
        description: description || "カスタム初期テンプレート",
        defaultTitle,
        markdown,
        builtIn: false,
      });
    } else {
      const idx = list.findIndex((t) => t.id === editingTemplateId);
      if (idx >= 0) {
        list[idx] = { ...list[idx], name, description, defaultTitle, markdown };
      }
    }
    closeTemplateEditor();
    void patchPrefs({ general: { projectTemplates: list } });
  }

  function renderOutputProfilesManager() {
    if (!currentPrefs || !currentPrefs.ai) return;
    const profiles = Array.isArray(currentPrefs.ai.outputProfiles) ? currentPrefs.ai.outputProfiles : [];
    const activeId = currentPrefs.ai.activeOutputProfileId || "standard";

    const sel = document.getElementById("pref-active-output-profile");
    if (sel) {
      sel.innerHTML = profiles.map((pr) => (
        `<option value="${escapeHtml(pr.id)}">${escapeHtml(pr.name)}</option>`
      )).join("");
      sel.value = profiles.some((pr) => pr.id === activeId) ? activeId : (profiles[0] ? profiles[0].id : "standard");
    }

    const listEl = document.getElementById("output-profiles-list");
    if (!listEl) return;
    listEl.innerHTML = profiles.map((pr) => {
      const isActive = pr.id === activeId;
      return `
        <div class="model-row" data-profile-row="${escapeHtml(pr.id)}">
          <div class="model-info">
            <div class="model-title-line">
              <span class="model-name">${escapeHtml(pr.name)}</span>
              <span class="model-size-tag">${pr.builtIn ? "標準" : "カスタム"}</span>
              ${isActive ? `<span class="model-status-tag">使用中</span>` : ""}
            </div>
            <div class="model-desc">${escapeHtml(pr.description || "")}</div>
            <div class="profile-prompt-preview">${escapeHtml(pr.prompt || "")}</div>
          </div>
          <div class="model-actions">
            ${isActive ? "" : `<button type="button" class="btn-secondary" data-use-profile="${escapeHtml(pr.id)}">選択</button>`}
            <button type="button" class="btn-secondary" data-edit-profile="${escapeHtml(pr.id)}">編集</button>
            ${pr.builtIn ? "" : `<button type="button" class="btn-danger" data-del-profile="${escapeHtml(pr.id)}">削除</button>`}
          </div>
        </div>
      `;
    }).join("");
  }

  function openOutputProfileEditor(profileId = null) {
    if (!currentPrefs || !currentPrefs.ai) return;
    const profiles = Array.isArray(currentPrefs.ai.outputProfiles) ? currentPrefs.ai.outputProfiles : [];
    const existing = profileId ? profiles.find((p) => p.id === profileId) : null;
    editingProfileId = existing ? existing.id : "__new__";

    const box = document.getElementById("output-profile-editor");
    const head = document.getElementById("profile-editor-heading");
    const nameEl = document.getElementById("profile-edit-name");
    const descEl = document.getElementById("profile-edit-desc");
    const promptEl = document.getElementById("profile-edit-prompt");
    if (!box || !nameEl) return;

    if (head) head.textContent = existing ? `出力スタイルを編集：${existing.name}` : "新しい出力スタイルを追加";
    nameEl.value = existing ? (existing.name || "") : "";
    if (descEl) descEl.value = existing ? (existing.description || "") : "";
    if (promptEl) promptEl.value = existing ? (existing.prompt || "") : "";
    box.classList.remove("hidden");
    nameEl.focus();
  }

  function closeOutputProfileEditor() {
    editingProfileId = null;
    document.getElementById("output-profile-editor")?.classList.add("hidden");
  }

  function saveOutputProfileFromEditor() {
    if (!currentPrefs || !currentPrefs.ai || !editingProfileId) return;
    const name = (document.getElementById("profile-edit-name")?.value || "").trim();
    const prompt = (document.getElementById("profile-edit-prompt")?.value || "").trim();
    if (!name || !prompt) return;
    const description = (document.getElementById("profile-edit-desc")?.value || "").trim();

    const list = (currentPrefs.ai.outputProfiles || []).map((p) => ({ ...p }));
    let nextActive = currentPrefs.ai.activeOutputProfileId || "standard";
    if (editingProfileId === "__new__") {
      const newId = `profile-custom-${Date.now().toString(36)}`;
      list.push({
        id: newId,
        name,
        description: description || "カスタム出力スタイル",
        prompt,
        builtIn: false,
      });
      nextActive = newId;
    } else {
      const idx = list.findIndex((p) => p.id === editingProfileId);
      if (idx >= 0) {
        list[idx] = { ...list[idx], name, description, prompt };
      }
    }
    closeOutputProfileEditor();
    void patchPrefs({ ai: { outputProfiles: list, activeOutputProfileId: nextActive } });
  }

  function renderWhisperModels() {
    const container = document.getElementById("whisper-models-list");
    if (!container) return;
    const selected = (currentPrefs && currentPrefs.transcription.whisperModel) || "ggml-large-v3-turbo-q5_0.bin";
    container.innerHTML = whisperModels.map((m) => {
      const isSelected = m.filename === selected;
      const isDl = downloadingModels.has(m.filename);
      const sizeText = m.actualSizeLabel || m.sizeLabel;
      return `
        <div class="model-row" data-model="${escapeHtml(m.filename)}">
          <div class="model-info">
            <div class="model-title-line">
              <span class="model-name">${escapeHtml(m.displayName)}</span>
              <span class="model-size-tag tabular-num">${escapeHtml(sizeText)}</span>
              ${m.recommended ? `<span class="model-status-tag">高精度・推奨</span>` : ""}
              ${m.installed ? `<span class="model-status-tag">取得済み</span>` : ""}
              ${isSelected ? `<span class="model-size-tag">使用中</span>` : ""}
            </div>
            <div class="model-desc">${escapeHtml(m.description)}</div>
            <div class="model-progress-wrap ${isDl ? "" : "hidden"}" id="prog-wrap-${escapeHtml(m.filename)}">
              <div class="model-progress-bar" id="prog-bar-${escapeHtml(m.filename)}"></div>
            </div>
          </div>
          <div class="model-actions">
            ${m.installed
              ? `${isSelected ? "" : `<button type="button" class="btn-secondary" data-use-model="${escapeHtml(m.filename)}">選択</button>`}
                 <button type="button" class="btn-danger" data-del-model="${escapeHtml(m.filename)}">削除</button>`
              : `<button type="button" class="btn-primary" data-dl-model="${escapeHtml(m.filename)}" ${isDl ? "disabled" : ""}>${isDl ? "取得中…" : "ダウンロード"}</button>`
            }
          </div>
        </div>
      `;
    }).join("");
  }

  async function toggleMicTest() {
    if (isMicTesting) {
      await stopMicTest();
    } else {
      const uid = document.getElementById("pref-input-device").value;
      try {
        await Bridge.invoke("startMicTest", { deviceUID: uid === "__system_default__" ? null : uid });
        isMicTesting = true;
        document.getElementById("btn-mic-test").textContent = "テスト停止";
      } catch (e) {
        console.error("マイクテスト開始失敗:", e);
      }
    }
  }

  async function stopMicTest() {
    isMicTesting = false;
    const btn = document.getElementById("btn-mic-test");
    if (btn) btn.textContent = "テスト開始";
    const fill = document.getElementById("mic-test-fill");
    if (fill) fill.style.transform = "scaleX(0)";
    if (Bridge && Bridge.isNative) {
      try { await Bridge.invoke("stopMicTest"); } catch {}
    }
  }

  function effectiveKeyFor(cmd) {
    const overrides = (currentPrefs && currentPrefs.shortcuts && currentPrefs.shortcuts.overrides) || {};
    if (Object.prototype.hasOwnProperty.call(overrides, cmd.id)) {
      return overrides[cmd.id] || "";
    }
    const preset = (currentPrefs && currentPrefs.shortcuts && currentPrefs.shortcuts.preset) || "standard";
    if (preset === "xmind" && cmd.xmindKey) return cmd.xmindKey;
    if (preset === "oneHandLeft" && cmd.oneHandKey) return cmd.oneHandKey;
    return cmd.defaultKey || "";
  }

  function isSingleKeyCombo(combo) {
    if (!combo) return false;
    const parts = combo.split("+");
    return !parts.some((p) => p === "cmd" || p === "ctrl" || p === "alt");
  }

  function renderShortcuts() {
    const container = document.getElementById("shortcut-list-container");
    if (!container || !currentPrefs) return;
    const q = (document.getElementById("shortcut-search").value || "").trim().toLowerCase();
    const assignable = commandCatalog.filter((c) => !c.id.startsWith("file.export.") && !c.id.startsWith("view.theme"));
    const filtered = !q ? assignable : assignable.filter((c) =>
      (c.title || "").toLowerCase().includes(q)
      || (c.category || "").toLowerCase().includes(q)
      || formatCombo(effectiveKeyFor(c)).toLowerCase().includes(q)
    );

    const byCat = new Map();
    for (const c of filtered) {
      const cat = c.category || "その他";
      if (!byCat.has(cat)) byCat.set(cat, []);
      byCat.get(cat).push(c);
    }

    let html = "";
    for (const [cat, items] of byCat.entries()) {
      html += `<div class="group-card"><div class="group-heading">${escapeHtml(cat)}</div>`;
      for (const cmd of items) {
        const eff = effectiveKeyFor(cmd);
        const presetKey = (() => {
          const pr = currentPrefs.shortcuts.preset || "standard";
          if (pr === "xmind" && cmd.xmindKey) return cmd.xmindKey;
          if (pr === "oneHandLeft" && cmd.oneHandKey) return cmd.oneHandKey;
          return cmd.defaultKey || "";
        })();
        const hasCustom = Object.prototype.hasOwnProperty.call(currentPrefs.shortcuts.overrides || {}, cmd.id);
        const options = [
          `<option value="__default__" ${!hasCustom ? "selected" : ""}>プリセット既定 (${escapeHtml(formatCombo(presetKey))})</option>`,
          ...ASSIGNABLE_COMBOS.map((opt) => {
            const lbl = opt.label || formatCombo(opt.combo);
            const selected = hasCustom && eff === opt.combo ? "selected" : "";
            return `<option value="${escapeHtml(opt.combo)}" ${selected}>${escapeHtml(lbl)}</option>`;
          }),
        ].join("");
        html += `
          <div class="setting-row">
            <div class="row-label"><div class="row-title">${escapeHtml(cmd.title)}</div></div>
            <select class="shortcut-select" data-cmd-id="${escapeHtml(cmd.id)}" data-cmd-scope="${escapeHtml(cmd.scope || "always")}">
              ${options}
            </select>
          </div>
        `;
      }
      html += `</div>`;
    }
    container.innerHTML = html || `<div class="group-card"><div class="setting-row"><div class="row-desc">一致するショートカットはありません。</div></div></div>`;
  }

  function bindEvents() {
    // ナビタブ切替
    document.querySelector(".settings-nav").addEventListener("click", (e) => {
      const btn = e.target.closest(".settings-nav-btn");
      if (!btn) return;
      selectTab(btn.dataset.tab);
    });

    // 1. 一般
    bindSegmented("pref-theme-mode", (v) => patchPrefs({ general: { themeMode: v } }));
    document.getElementById("pref-launch-action").addEventListener("change", (e) => patchPrefs({ general: { launchAction: e.target.value } }));
    document.getElementById("pref-show-script").addEventListener("change", (e) => patchPrefs({ general: { showScriptSidebar: e.target.checked } }));
    document.getElementById("pref-show-transcript").addEventListener("change", (e) => patchPrefs({ general: { showTranscriptPane: e.target.checked } }));
    document.getElementById("pref-restore-viewport").addEventListener("change", (e) => patchPrefs({ general: { restoreViewport: e.target.checked } }));
    document.getElementById("pref-confirm-delete").addEventListener("change", (e) => patchPrefs({ general: { confirmDeleteWithChildren: e.target.checked } }));
    document.getElementById("pref-daily-backup").addEventListener("change", (e) => patchPrefs({ general: { dailyBackup: e.target.checked } }));
    document.getElementById("pref-debug-mode").addEventListener("change", (e) => patchPrefs({ general: { debugMode: e.target.checked } }));
    document.getElementById("pref-default-template")?.addEventListener("change", (e) => patchPrefs({ general: { defaultTemplateId: e.target.value } }));
    document.getElementById("btn-add-template")?.addEventListener("click", () => openTemplateEditor(null));
    document.getElementById("btn-tpl-cancel")?.addEventListener("click", closeTemplateEditor);
    document.getElementById("btn-tpl-save")?.addEventListener("click", saveTemplateFromEditor);
    document.getElementById("template-manager-list")?.addEventListener("click", (e) => {
      const defBtn = e.target.closest("button[data-set-default-tpl]");
      if (defBtn) {
        void patchPrefs({ general: { defaultTemplateId: defBtn.dataset.setDefaultTpl } });
        return;
      }
      const editBtn = e.target.closest("button[data-edit-tpl]");
      if (editBtn) {
        openTemplateEditor(editBtn.dataset.editTpl);
        return;
      }
      const delBtn = e.target.closest("button[data-del-tpl]");
      if (delBtn && currentPrefs && currentPrefs.general) {
        const id = delBtn.dataset.delTpl;
        const nextList = (currentPrefs.general.projectTemplates || []).filter((t) => t.id !== id || t.builtIn);
        const nextDef = currentPrefs.general.defaultTemplateId === id ? "blank" : currentPrefs.general.defaultTemplateId;
        void patchPrefs({ general: { projectTemplates: nextList, defaultTemplateId: nextDef } });
      }
    });

    document.getElementById("btn-reveal-data-folder").addEventListener("click", () => {
      Bridge && Bridge.invoke("revealDataFolder");
    });

    const backdrop = document.getElementById("settings-confirm-backdrop");
    document.getElementById("btn-reset-all-prefs").addEventListener("click", () => backdrop.classList.remove("hidden"));
    document.getElementById("btn-confirm-cancel").addEventListener("click", () => backdrop.classList.add("hidden"));
    document.getElementById("btn-confirm-reset").addEventListener("click", async () => {
      backdrop.classList.add("hidden");
      if (Bridge && Bridge.isNative) {
        const res = await Bridge.invoke("resetAllPrefs");
        if (res && res.prefs) {
          currentPrefs = res.prefs;
          renderPrefs();
        }
      }
    });

    // 2. AI・URLと要約
    bindSegmented("pref-url-fetch-permission", (v) => patchPrefs({ ai: { urlFetchPermission: v } }));
    document.getElementById("pref-active-output-profile")?.addEventListener("change", (e) => patchPrefs({ ai: { activeOutputProfileId: e.target.value } }));
    document.getElementById("btn-add-output-profile")?.addEventListener("click", () => openOutputProfileEditor(null));
    document.getElementById("btn-profile-cancel")?.addEventListener("click", closeOutputProfileEditor);
    document.getElementById("btn-profile-save")?.addEventListener("click", saveOutputProfileFromEditor);
    document.getElementById("pref-custom-global-rule")?.addEventListener("change", (e) => patchPrefs({ ai: { customGlobalRule: e.target.value.trim() } }));
    document.getElementById("output-profiles-list")?.addEventListener("click", (e) => {
      const useBtn = e.target.closest("button[data-use-profile]");
      if (useBtn) {
        void patchPrefs({ ai: { activeOutputProfileId: useBtn.dataset.useProfile } });
        return;
      }
      const editBtn = e.target.closest("button[data-edit-profile]");
      if (editBtn) {
        openOutputProfileEditor(editBtn.dataset.editProfile);
        return;
      }
      const delBtn = e.target.closest("button[data-del-profile]");
      if (delBtn && currentPrefs && currentPrefs.ai) {
        const id = delBtn.dataset.delProfile;
        const nextList = (currentPrefs.ai.outputProfiles || []).filter((p) => p.id !== id || p.builtIn);
        const nextActive = currentPrefs.ai.activeOutputProfileId === id ? "standard" : currentPrefs.ai.activeOutputProfileId;
        void patchPrefs({ ai: { outputProfiles: nextList, activeOutputProfileId: nextActive } });
      }
    });

    document.getElementById("pref-ai-enabled").addEventListener("change", (e) => patchPrefs({ drop: { aiEnabled: e.target.checked } }));
    document.getElementById("pref-drop-default-mode").addEventListener("change", (e) => patchPrefs({ drop: { defaultMode: e.target.value } }));
    bindSegmented("pref-invert-modifier", (v) => patchPrefs({ drop: { invertModifier: v } }));
    document.getElementById("pref-show-toolbar-toggle").addEventListener("change", (e) => patchPrefs({ drop: { showToolbarToggle: e.target.checked } }));
    document.getElementById("pref-keep-raw-quote").addEventListener("change", (e) => patchPrefs({ drop: { keepRawQuote: e.target.checked } }));
    document.getElementById("pref-parent-target").addEventListener("change", (e) => patchPrefs({ drop: { parentTarget: e.target.value } }));
    document.getElementById("pref-blank-target").addEventListener("change", (e) => patchPrefs({ drop: { blankTarget: e.target.value } }));

    document.getElementById("pref-summary-engine").addEventListener("change", (e) => patchPrefs({ summary: { engine: e.target.value } }));
    document.getElementById("pref-anthropic-key").addEventListener("change", (e) => patchPrefs({ summary: { anthropicApiKey: e.target.value.trim() } }));
    document.getElementById("pref-openai-key").addEventListener("change", (e) => patchPrefs({ summary: { openaiApiKey: e.target.value.trim() } }));
    document.getElementById("pref-api-model").addEventListener("change", (e) => patchPrefs({ summary: { apiModel: e.target.value.trim() } }));
    bindSegmented("pref-summary-max-chars", (v) => patchPrefs({ summary: { maxChars: Number(v) } }));
    bindSegmented("pref-summary-style", (v) => patchPrefs({ summary: { style: v } }));
    document.getElementById("pref-custom-instruction").addEventListener("change", (e) => patchPrefs({ summary: { customInstruction: e.target.value } }));
    document.getElementById("pref-timeout-sec").addEventListener("input", (e) => {
      document.getElementById("val-timeout-sec").textContent = `${e.target.value} 秒`;
    });
    document.getElementById("pref-timeout-sec").addEventListener("change", (e) => patchPrefs({ summary: { timeoutSec: Number(e.target.value) } }));
    document.getElementById("pref-fallback-local").addEventListener("change", (e) => patchPrefs({ summary: { fallbackToLocal: e.target.checked } }));

    document.getElementById("btn-test-summary").addEventListener("click", async () => {
      const btn = document.getElementById("btn-test-summary");
      const out = document.getElementById("test-summary-output");
      btn.disabled = true;
      btn.textContent = "要約中…";
      out.classList.remove("hidden");
      out.textContent = "テスト要約を実行しています…";
      const t0 = performance.now();
      try {
        const res = await Bridge.invoke("summarize", {
          text: "えー、機材はカメラより先にピンマイクと照明に投資すべきで、音がクリアだと視聴維持率が15%変わります。",
        });
        const dt = ((performance.now() - t0) / 1000).toFixed(2);
        out.textContent = `結果: 「${res.summary}」（${res.engine} / ${dt}秒）`;
      } catch (err) {
        out.textContent = `エラー: ${err.message || err}`;
      } finally {
        btn.disabled = false;
        btn.textContent = "試しに要約";
      }
    });

    document.getElementById("pref-ai-agent-engine")?.addEventListener("change", (e) => {
      patchPrefs({ ai: { agentEngine: e.target.value } }).then(() => refreshPlatformInfo());
    });
    document.getElementById("pref-ai-claude-model")?.addEventListener("change", (e) => {
      const val = e.target.value;
      const customRow = document.getElementById("row-ai-claude-model-custom");
      const customInp = document.getElementById("pref-ai-claude-model-custom");
      if (val === "__custom__") {
        if (customRow) customRow.classList.remove("hidden");
        if (customInp) customInp.focus();
        return;
      }
      if (customRow) customRow.classList.add("hidden");
      patchPrefs({ ai: { claudeModel: val } }).then(() => refreshPlatformInfo());
    });
    document.getElementById("pref-ai-claude-model-custom")?.addEventListener("change", (e) => {
      const raw = e.target.value.trim();
      const nextVal = raw && !raw.startsWith("-") ? raw : "sonnet";
      patchPrefs({ ai: { claudeModel: nextVal } }).then(() => refreshPlatformInfo());
    });
    document.getElementById("pref-ai-claude-effort")?.addEventListener("change", (e) => {
      patchPrefs({ ai: { claudeEffort: e.target.value } }).then(() => refreshPlatformInfo());
    });
    document.getElementById("pref-ai-codex-model")?.addEventListener("change", (e) => {
      const raw = e.target.value.trim();
      const nextVal = !raw || raw.startsWith("-") ? "cli-default" : raw;
      patchPrefs({ ai: { codexModel: nextVal } }).then(() => refreshPlatformInfo());
    });
    document.getElementById("pref-ai-codex-effort")?.addEventListener("change", (e) => {
      patchPrefs({ ai: { codexEffort: e.target.value } }).then(() => refreshPlatformInfo());
    });
    document.getElementById("pref-ai-anthropic-model")?.addEventListener("change", (e) => {
      patchPrefs({ ai: { anthropicModel: e.target.value.trim() } }).then(() => refreshPlatformInfo());
    });
    document.getElementById("pref-ai-openai-model")?.addEventListener("change", (e) => {
      patchPrefs({ ai: { openaiModel: e.target.value.trim() } }).then(() => refreshPlatformInfo());
    });
    document.getElementById("pref-gemini-key")?.addEventListener("change", (e) => {
      patchPrefs({ ai: { geminiApiKey: e.target.value.trim() } }).then(() => refreshPlatformInfo());
    });
    document.getElementById("pref-gemini-model")?.addEventListener("change", (e) => {
      patchPrefs({ ai: { geminiModel: e.target.value.trim() } }).then(() => refreshPlatformInfo());
    });
    document.getElementById("btn-refresh-ai-engines")?.addEventListener("click", () => {
      refreshPlatformInfo();
    });

    // 3. 文字起こし
    document.getElementById("pref-input-device").addEventListener("change", (e) => {
      const val = e.target.value === "__system_default__" ? null : e.target.value;
      patchPrefs({ transcription: { inputDeviceUID: val } });
      if (isMicTesting) {
        stopMicTest().then(toggleMicTest);
      }
    });
    document.getElementById("btn-refresh-devices").addEventListener("click", refreshInputDevices);
    document.getElementById("btn-mic-test").addEventListener("click", toggleMicTest);

    bindSegmented("pref-recording-mode", (v) => patchPrefs({ transcription: { recordingMode: v } }));
    document.getElementById("pref-self-speaker-name")?.addEventListener("change", (e) => {
      patchPrefs({ transcription: { selfSpeakerName: e.target.value.trim() || "自分" } });
    });
    document.getElementById("pref-diarize-speakers")?.addEventListener("change", (e) => {
      patchPrefs({ transcription: { diarizeSpeakers: e.target.checked } });
    });
    bindSegmented("pref-diarize-sensitivity", (v) => patchPrefs({ transcription: { diarizeSensitivity: v } }));
    document.getElementById("btn-open-sysaudio-perm")?.addEventListener("click", () => {
      Bridge && Bridge.invoke("openSystemAudioSettings").catch(() => {});
    });

    bindSegmented("pref-vad-sensitivity", (v) => patchPrefs({ transcription: { vadSensitivity: v } }));
    document.getElementById("pref-silence-sec").addEventListener("input", (e) => {
      document.getElementById("val-silence-sec").textContent = `${Number(e.target.value).toFixed(1)} 秒`;
    });
    document.getElementById("pref-silence-sec").addEventListener("change", (e) => patchPrefs({ transcription: { silenceSec: Number(e.target.value) } }));
    document.getElementById("pref-max-chunk-sec").addEventListener("input", (e) => {
      document.getElementById("val-max-chunk-sec").textContent = `${e.target.value} 秒`;
    });
    document.getElementById("pref-max-chunk-sec").addEventListener("change", (e) => patchPrefs({ transcription: { maxChunkSec: Number(e.target.value) } }));
    document.getElementById("pref-remove-fillers").addEventListener("change", (e) => patchPrefs({ transcription: { removeFillers: e.target.checked } }));
    document.getElementById("pref-filler-words")?.addEventListener("change", (e) => {
      const words = String(e.target.value || "")
        .split(/[、,，\n]+/)
        .map((w) => w.trim())
        .filter(Boolean);
      patchPrefs({ transcription: { fillerWords: words } });
    });
    document.getElementById("pref-tidy-transcript").addEventListener("change", (e) => patchPrefs({ transcription: { tidyTranscript: e.target.checked } }));
    document.getElementById("pref-auto-place-on-map")?.addEventListener("change", (e) => {
      patchPrefs({ transcription: { autoPlaceOnMap: e.target.checked } });
    });
    document.getElementById("pref-auto-place-granularity")?.addEventListener("change", (e) => {
      patchPrefs({ transcription: { autoPlaceGranularity: e.target.value } });
    });
    document.getElementById("pref-auto-follow-mode").addEventListener("change", (e) => patchPrefs({
      transcription: { autoFollowMode: e.target.value, autoFollow: e.target.value !== "off" },
    }));
    bindSegmented("pref-auto-follow-strictness", (v) => patchPrefs({ transcription: { autoFollowStrictness: v } }));
    document.getElementById("pref-auto-follow-append-spoken-note")?.addEventListener("change", (e) => patchPrefs({ transcription: { autoFollowAppendSpokenNote: e.target.checked } }));
    document.getElementById("pref-unload-on-stop").addEventListener("change", (e) => patchPrefs({ transcription: { unloadModelOnStop: e.target.checked } }));

    // Whisper モデル操作（選択 / ダウンロード / 削除）
    document.getElementById("whisper-models-list").addEventListener("click", async (e) => {
      const useBtn = e.target.closest("button[data-use-model]");
      if (useBtn) {
        await patchPrefs({ transcription: { whisperModel: useBtn.dataset.useModel } });
        return;
      }
      const dlBtn = e.target.closest("button[data-dl-model]");
      if (dlBtn) {
        const filename = dlBtn.dataset.dlModel;
        downloadingModels.add(filename);
        renderWhisperModels();
        try {
          const res = await Bridge.invoke("downloadWhisperModel", { filename });
          if (res && Array.isArray(res.models)) whisperModels = res.models;
          await patchPrefs({ transcription: { whisperModel: filename } });
        } catch (err) {
          console.error("モデルダウンロード失敗:", err);
        } finally {
          downloadingModels.delete(filename);
          renderWhisperModels();
        }
        return;
      }
      const delBtn = e.target.closest("button[data-del-model]");
      if (delBtn) {
        const filename = delBtn.dataset.delModel;
        try {
          const res = await Bridge.invoke("deleteWhisperModel", { filename });
          if (res && Array.isArray(res.models)) whisperModels = res.models;
          renderWhisperModels();
        } catch (err) {
          console.error("モデル削除失敗:", err);
        }
      }
    });

    // 4. キャンバス
    document.getElementById("pref-wheel-mode").addEventListener("change", (e) => patchPrefs({ canvas: { wheelMode: e.target.value } }));
    document.getElementById("pref-blank-drag").addEventListener("change", (e) => patchPrefs({ canvas: { blankDragAction: e.target.value } }));
    document.getElementById("pref-hover-delay").addEventListener("change", (e) => patchPrefs({ canvas: { hoverMenuDelayMs: Number(e.target.value) } }));
    bindSegmented("pref-minimap-mode", (v) => patchPrefs({ canvas: { minimapMode: v } }));
    document.getElementById("pref-auto-layout").addEventListener("change", (e) => patchPrefs({ canvas: { autoLayoutOnEdit: e.target.checked } }));
    document.getElementById("pref-align-siblings").addEventListener("change", (e) => patchPrefs({ canvas: { alignSiblingWidths: e.target.checked } }));
    bindSegmented("pref-node-wrap", (v) => patchPrefs({ canvas: { nodeWrapWidth: v } }));
    bindSegmented("pref-edge-style", (v) => patchPrefs({ canvas: { edgeStyle: v } }));
    bindSegmented("pref-spacing", (v) => patchPrefs({ canvas: { spacing: v } }));
    document.getElementById("pref-show-grid").addEventListener("change", (e) => patchPrefs({ canvas: { showGrid: e.target.checked } }));
    bindSegmented("pref-note-mode", (v) => patchPrefs({ canvas: { noteDisplayMode: v } }));
    document.getElementById("pref-animate-nav").addEventListener("change", (e) => patchPrefs({ canvas: { animateNavigation: e.target.checked } }));

    // 5. カンペ
    document.getElementById("pref-prompter-open-in").addEventListener("change", (e) => patchPrefs({ prompter: { openIn: e.target.value } }));
    document.getElementById("pref-prompter-screen").addEventListener("change", (e) => {
      const val = e.target.value === "__last_position__" ? null : e.target.value;
      patchPrefs({ prompter: { screenId: val } });
    });
    document.getElementById("pref-prompter-top").addEventListener("change", (e) => patchPrefs({ prompter: { alwaysOnTop: e.target.checked } }));
    bindSegmented("pref-prompter-color-theme", (v) => patchPrefs({ prompter: { colorTheme: v } }));
    document.getElementById("pref-prompter-brightness")?.addEventListener("input", (e) => {
      const b = Math.max(50, Math.min(100, Math.round(Number(e.target.value) || 100)));
      const valEl = document.getElementById("val-prompter-brightness");
      if (valEl) valEl.textContent = `${b}%`;
      patchPrefs({ prompter: { brightness: b } });
    });
    document.getElementById("pref-prompter-scale").addEventListener("input", (e) => {
      document.getElementById("val-prompter-scale").textContent = `${Math.round(Number(e.target.value) * 100)}%`;
    });
    document.getElementById("pref-prompter-scale").addEventListener("change", (e) => patchPrefs({ prompter: { fontScale: Number(e.target.value) } }));
    bindSegmented("pref-prompter-mirror", (v) => patchPrefs({ prompter: { mirror: v } }));
    bindSegmented("pref-prompter-spoken", (v) => patchPrefs({ prompter: { spokenItems: v } }));
    document.getElementById("pref-prompter-details").addEventListener("change", (e) => patchPrefs({ prompter: { showDetails: e.target.checked } }));
    bindSegmented("pref-prompter-layout", (v) => patchPrefs({ prompter: { layout: v } }));
    document.getElementById("pref-cue-banner-sec").addEventListener("change", (e) => patchPrefs({ prompter: { cueBannerSec: Number(e.target.value) } }));
    document.getElementById("pref-show-timer").addEventListener("change", (e) => patchPrefs({ prompter: { showTimer: e.target.checked } }));
    bindSegmented("pref-timer-mode", (v) => patchPrefs({ prompter: { timerMode: v } }));
    document.getElementById("pref-target-min").addEventListener("input", (e) => {
      const m = Number(e.target.value);
      document.getElementById("val-target-min").textContent = m === 0 ? "設定しない" : `${m} 分`;
    });
    document.getElementById("pref-target-min").addEventListener("change", (e) => patchPrefs({ prompter: { targetDurationMin: Number(e.target.value) } }));
    document.getElementById("pref-open-prompter-on-rec").addEventListener("change", (e) => patchPrefs({ recording: { openPrompterOnRecord: e.target.checked } }));
    document.getElementById("pref-confirm-stop").addEventListener("change", (e) => patchPrefs({ recording: { confirmStop: e.target.checked } }));

    // 6. ショートカット
    bindSegmented("pref-shortcut-preset", (v) => patchPrefs({ shortcuts: { preset: v } }));
    document.getElementById("shortcut-search").addEventListener("input", renderShortcuts);
    document.getElementById("shortcut-list-container").addEventListener("change", (e) => {
      const sel = e.target.closest("select.shortcut-select");
      if (!sel || !currentPrefs) return;
      const cmdId = sel.dataset.cmdId;
      const scope = sel.dataset.cmdScope || "always";
      const val = sel.value;
      const alertEl = document.getElementById("shortcut-conflict-alert");
      const nextOverrides = { ...(currentPrefs.shortcuts.overrides || {}) };

      if (val === "__default__") {
        delete nextOverrides[cmdId];
        alertEl.classList.add("hidden");
        patchPrefs({ shortcuts: { overrides: nextOverrides } });
        return;
      }
      if (scope === "always" && isSingleKeyCombo(val)) {
        alertEl.textContent = "文字入力と干渉しないよう、修飾キーを含むショートカットを割り当ててください。";
        alertEl.classList.remove("hidden");
        renderShortcuts();
        return;
      }
      const clash = commandCatalog.find((other) => {
        if (other.id === cmdId) return false;
        const sameScope = other.scope === scope || other.scope === "always" || scope === "always";
        return sameScope && val !== "" && effectiveKeyFor(other) === val;
      });
      if (clash) {
        alertEl.textContent = `「${formatCombo(val)}」は「${clash.title}」と重複しています。`;
        alertEl.classList.remove("hidden");
        renderShortcuts();
        return;
      }
      alertEl.classList.add("hidden");
      nextOverrides[cmdId] = val;
      patchPrefs({ shortcuts: { overrides: nextOverrides } });
    });

    // タブ単位リセット
    document.querySelectorAll("button[data-reset-tab]").forEach((btn) => {
      btn.addEventListener("click", () => {
        const tab = btn.dataset.resetTab;
        if (tab === "general") {
          patchPrefs({ general: { themeMode: "system", launchAction: "lastProject", showScriptSidebar: true, showTranscriptPane: true, restoreViewport: true, confirmDeleteWithChildren: false, dailyBackup: true, debugMode: false, defaultTemplateId: "blank", projectTemplates: [] } });
        } else if (tab === "drop") {
          patchPrefs({
            drop: { aiEnabled: true, defaultMode: "raw", invertModifier: "option", showToolbarToggle: true, parentTarget: "selected", blankTarget: "currentOrRoot", keepRawQuote: true },
            summary: { engine: "claude-sonnet", maxChars: 25, style: "headline", customInstruction: "", timeoutSec: 15, fallbackToLocal: true },
            ai: {
              agentEngine: "auto",
              claudeModel: "sonnet",
              claudeEffort: "medium",
              codexModel: "cli-default",
              codexEffort: "cli-default",
              anthropicModel: "",
              openaiModel: "",
              geminiModel: "",
              urlFetchPermission: "ask",
              activeOutputProfileId: "standard",
              customGlobalRule: "",
              outputProfiles: [],
            },
          }).then(() => refreshPlatformInfo());
        } else if (tab === "transcription") {
          patchPrefs({
            transcription: {
              inputDeviceUID: null,
              recordingMode: "mic",
              selfSpeakerName: "自分",
              diarizeSpeakers: true,
              diarizeSensitivity: "standard",
              vadSensitivity: "standard",
              silenceSec: 0.7,
              maxChunkSec: 8,
              removeFillers: true,
              fillerWords: ["えーっと", "えっとですね", "えーとですね", "えっと", "えーと", "えー", "あのー", "あのですね", "あの", "そのー", "うーん", "うんと", "んー", "あー", "まあ", "まぁ", "なんかその", "なんか"],
              autoFollow: true,
              autoFollowMode: "auto",
              autoFollowStrictness: "standard",
              autoFollowAppendSpokenNote: false,
              autoPlaceOnMap: false,
              autoPlaceStyle: "compact",
              autoPlaceGranularity: "standard",
              tidyTranscript: false,
              unloadModelOnStop: true,
              whisperModel: "ggml-large-v3-turbo-q5_0.bin",
            },
          });
        } else if (tab === "canvas") {
          patchPrefs({ canvas: { wheelMode: "xmind", blankDragAction: "marquee", edgeStyle: "elbow", spacing: "standard", nodeWrapWidth: "normal", alignSiblingWidths: true, hoverMenuDelayMs: 1000, minimapMode: "auto", showGrid: false, noteDisplayMode: "icon", animateNavigation: false, autoLayoutOnEdit: true } });
        } else if (tab === "prompter") {
          patchPrefs({
            prompter: { openIn: "overlay", screenId: null, fontScale: 1.0, mirror: "none", spokenItems: "dim", showDetails: true, showTimer: true, timerMode: "elapsed", targetDurationMin: 0, cueBannerSec: 0, layout: "twoColumns", alwaysOnTop: false, colorTheme: "studio-dark", brightness: 100 },
            recording: { confirmStop: true, openPrompterOnRecord: false },
          });
        } else if (tab === "shortcuts") {
          patchPrefs({ shortcuts: { preset: "standard", overrides: {} } });
        }
      });
    });

    window.addEventListener("beforeunload", () => {
      if (isMicTesting) stopMicTest();
    });
  }

  // Rust バックエンドからのリアルタイムイベント受信
  window.__scriptMapSettingsEvent = function (ev) {
    if (!ev || !ev.type) return;
    if (ev.type === "selectTab" && ev.tab) {
      selectTab(ev.tab);
      return;
    }
    if (ev.type === "prefsChanged" && ev.prefs) {
      currentPrefs = ev.prefs;
      renderPrefs();
      void refreshPlatformInfo();
      return;
    }
    if (ev.type === "commandCatalog" && Array.isArray(ev.commands)) {
      commandCatalog = ev.commands;
      renderShortcuts();
      return;
    }
    if (ev.type === "audioLevel") {
      const fill = document.getElementById("mic-test-fill");
      if (fill) {
        const ratio = Math.max(0, Math.min(1, Number(ev.level || 0)));
        fill.style.transform = `scaleX(${ratio.toFixed(3)})`;
      }
      return;
    }
    if (ev.type === "whisperModelDownloadProgress" && ev.filename) {
      const bar = document.getElementById(`prog-bar-${ev.filename}`);
      const wrap = document.getElementById(`prog-wrap-${ev.filename}`);
      if (wrap) wrap.classList.remove("hidden");
      if (bar) {
        const pct = Math.max(2, Math.min(100, Math.round(Number(ev.progress || 0) * 100)));
        bar.style.width = `${pct}%`;
      }
    }
  };

  async function init() {
    bindEvents();
    if (!Bridge || !Bridge.isNative) return;
    try {
      const [prefRes, catRes] = await Promise.all([
        Bridge.invoke("loadPrefs"),
        Bridge.invoke("getCommandCatalog"),
      ]);
      if (prefRes && prefRes.prefs) {
        currentPrefs = prefRes.prefs;
        renderPrefs();
      }
      if (catRes && Array.isArray(catRes.commands)) {
        commandCatalog = catRes.commands;
      }
      await refreshPlatformInfo();
      await refreshWhisperModels();
      await refreshInputDevices();
      await refreshMonitors();
      if (prefRes && prefRes.initialTab) {
        selectTab(prefRes.initialTab);
      }
    } catch (e) {
      console.error("設定初期化失敗:", e);
    }
  }

  init();
})();
