// Tauri v2 ネイティブメニューバー構築・動的ショートカット/状態同期・ペイン別 Select All (⌘A / Ctrl+A)

use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tauri::menu::{
    CheckMenuItem, CheckMenuItemBuilder, Menu, MenuItem, MenuItemBuilder, PredefinedMenuItem,
    Submenu, SubmenuBuilder,
};
use tauri::{AppHandle, Wry};

/// 動的更新対象メニュー項目のラッパー
enum ManagedItem {
    Normal(MenuItem<Wry>),
    Check(CheckMenuItem<Wry>),
}

impl ManagedItem {
    fn set_text(&self, text: &str) {
        match self {
            ManagedItem::Normal(it) => {
                let _ = it.set_text(text);
            }
            ManagedItem::Check(it) => {
                let _ = it.set_text(text);
            }
        }
    }

    fn set_enabled(&self, enabled: bool) {
        match self {
            ManagedItem::Normal(it) => {
                let _ = it.set_enabled(enabled);
            }
            ManagedItem::Check(it) => {
                let _ = it.set_enabled(enabled);
            }
        }
    }

    fn set_checked(&self, checked: bool) {
        if let ManagedItem::Check(it) = self {
            let _ = it.set_checked(checked);
        }
    }

    fn set_accelerator(&self, accel: Option<&str>) {
        match self {
            ManagedItem::Normal(it) => {
                let _ = it.set_accelerator(accel);
            }
            ManagedItem::Check(it) => {
                let _ = it.set_accelerator(accel);
            }
        }
    }
}

#[derive(Clone, Default)]
pub struct MenuRegistry {
    items: Arc<Mutex<HashMap<String, ManagedItem>>>,
    base_titles: Arc<Mutex<HashMap<String, String>>>,
    last_texts: Arc<Mutex<HashMap<String, String>>>,
    last_enabled: Arc<Mutex<HashMap<String, bool>>>,
    last_checked: Arc<Mutex<HashMap<String, bool>>>,
    last_accels: Arc<Mutex<HashMap<String, Option<String>>>>,
}

impl MenuRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// メニューを作り直す前に、前の項目の記録を捨てる
    pub fn clear(&self) {
        self.items.lock().unwrap().clear();
        self.base_titles.lock().unwrap().clear();
        self.last_texts.lock().unwrap().clear();
        self.last_enabled.lock().unwrap().clear();
        self.last_checked.lock().unwrap().clear();
        self.last_accels.lock().unwrap().clear();
    }

    fn register_normal(
        &self,
        app: &AppHandle<Wry>,
        id: &str,
        title: &str,
        accel: Option<&str>,
    ) -> tauri::Result<MenuItem<Wry>> {
        let mut b = MenuItemBuilder::with_id(id, title);
        let init_accel = accel.filter(|a| !a.is_empty()).map(|a| a.to_string());
        if let Some(ref a) = init_accel {
            b = b.accelerator(a);
        }
        let item = b.build(app)?;
        self.items
            .lock()
            .unwrap()
            .insert(id.to_string(), ManagedItem::Normal(item.clone()));
        self.base_titles
            .lock()
            .unwrap()
            .insert(id.to_string(), title.to_string());
        self.last_texts
            .lock()
            .unwrap()
            .insert(id.to_string(), title.to_string());
        self.last_enabled
            .lock()
            .unwrap()
            .insert(id.to_string(), true);
        self.last_accels
            .lock()
            .unwrap()
            .insert(id.to_string(), init_accel);
        Ok(item)
    }

    fn register_check(
        &self,
        app: &AppHandle<Wry>,
        id: &str,
        title: &str,
        accel: Option<&str>,
        checked: bool,
    ) -> tauri::Result<CheckMenuItem<Wry>> {
        let mut b = CheckMenuItemBuilder::with_id(id, title).checked(checked);
        let init_accel = accel.filter(|a| !a.is_empty()).map(|a| a.to_string());
        if let Some(ref a) = init_accel {
            b = b.accelerator(a);
        }
        let item = b.build(app)?;
        self.items
            .lock()
            .unwrap()
            .insert(id.to_string(), ManagedItem::Check(item.clone()));
        self.base_titles
            .lock()
            .unwrap()
            .insert(id.to_string(), title.to_string());
        self.last_texts
            .lock()
            .unwrap()
            .insert(id.to_string(), title.to_string());
        self.last_enabled
            .lock()
            .unwrap()
            .insert(id.to_string(), true);
        self.last_checked
            .lock()
            .unwrap()
            .insert(id.to_string(), checked);
        self.last_accels
            .lock()
            .unwrap()
            .insert(id.to_string(), init_accel);
        Ok(item)
    }

    /// WebUI からの setMenuState ペイロードを差分のみネイティブメニューへ反映する（AppKit 無駄更新 0回）
    pub fn apply_state(&self, payload: &Value) {
        let items = self.items.lock().unwrap();
        let mut bases = self.base_titles.lock().unwrap();
        let mut last_texts = self.last_texts.lock().unwrap();
        let mut last_enabled = self.last_enabled.lock().unwrap();
        let mut last_checked = self.last_checked.lock().unwrap();
        let mut last_accels = self.last_accels.lock().unwrap();

        if let Some(titles) = payload.get("titles").and_then(|v| v.as_object()) {
            for (id, val) in titles {
                if let Some(title) = val.as_str() {
                    bases.insert(id.clone(), title.to_string());
                    if last_texts.get(id).map(|s| s.as_str()) != Some(title) {
                        if let Some(item) = items.get(id) {
                            item.set_text(title);
                        }
                        last_texts.insert(id.clone(), title.to_string());
                    }
                }
            }
        }

        if let Some(enabled) = payload.get("enabled").and_then(|v| v.as_object()) {
            for (id, val) in enabled {
                if let Some(on) = val.as_bool() {
                    if last_enabled.get(id).copied() != Some(on) {
                        if let Some(item) = items.get(id) {
                            item.set_enabled(on);
                        }
                        last_enabled.insert(id.clone(), on);
                    }
                }
            }
        }

        if let Some(checked) = payload.get("checked").and_then(|v| v.as_object()) {
            for (id, val) in checked {
                if let Some(on) = val.as_bool() {
                    if last_checked.get(id).copied() != Some(on) {
                        if let Some(item) = items.get(id) {
                            item.set_checked(on);
                        }
                        last_checked.insert(id.clone(), on);
                    }
                }
            }
        }

        if let Some(keys) = payload.get("keys").and_then(|v| v.as_object()) {
            for (id, val) in keys {
                let Some(combo) = val.as_str() else { continue };
                let Some(item) = items.get(id) else { continue };
                let base = bases
                    .get(id)
                    .cloned()
                    .unwrap_or_else(|| id.clone());
                let (next_accel, next_text) = if combo.is_empty() {
                    (None, base)
                } else if let Some(accel) = combo_to_tauri_accelerator(combo) {
                    (Some(accel), base)
                } else {
                    // 修飾キーなしの単一文字キーは入力保護のためアクセラレータにせず題名右へ表示（P1-6 / P2-13）
                    let disp = format_combo_display(combo);
                    let txt = if disp.is_empty() {
                        base
                    } else {
                        format!("{}（{}）", base, disp)
                    };
                    (None, txt)
                };

                if last_accels.get(id) != Some(&next_accel) {
                    item.set_accelerator(next_accel.as_deref());
                    last_accels.insert(id.clone(), next_accel);
                }
                if last_texts.get(id).map(|s| s.as_str()) != Some(next_text.as_str()) {
                    item.set_text(&next_text);
                    last_texts.insert(id.clone(), next_text);
                }
            }
        }
    }
}

/// 別ウインドウ前面時に先にメインウインドウへフォーカスを戻すべきコマンド一覧（P1-10）
pub fn should_focus_main_window(cmd_id: &str) -> bool {
    matches!(
        cmd_id,
        "cue.quickAdd"
            | "app.palette"
            | "find.open"
            | "find.openReplace"
            | "find.next"
            | "find.prev"
            | "file.newProject"
            | "file.createFromUrl"
            | "file.open"
            | "file.importAudio"
            | "file.importZoomFolder"
            | "file.editScript"
            | "help.shortcuts"
            | "node.addFloating"
            | "node.addChild"
            | "node.addSibling"
            | "node.addSiblingEnd"
            | "node.detachToFloating"
            | "node.edit"
            | "node.delete"
            | "node.duplicate"
            | "node.foldLevel1"
            | "node.foldLevel2"
            | "node.foldLevel3"
            | "node.foldCompletedBranches"
            | "node.toggleBoundary"
            | "node.addSummary"
            | "node.aiSummarizeSelection"
            | "node.editCallout"
            | "node.expandNoteToChildren"
            | "node.expandAllNotesToChildren"
            | "node.moveUp"
            | "node.moveDown"
            | "node.outdent"
            | "view.focusPendingOnly"
            | "view.toggleMinimap"
            | "drop.addDefault"
            | "drop.addInverted"
            | "drop.linkSpoken"
            | "inbox.stash"
            | "script.addInline"
            | "mode.toggleRecord"
            | "progress.checkMissed"
            | "view.toggleInspector"
            | "view.openAI"
            | "view.openHistory"
            | "view.modeMap"
            | "view.modeOutline"
            | "view.modeMatrix"
            | "view.modeMinutes"
            | "view.openContext"
            | "minutes.build"
            | "mode.meeting"
            | "mode.shoot"
            | "jump.source"
    )
}

/// 正規化コンボ文字列（例: "shift+cmd+/"）を Tauri の Accelerator 形式へ変換
/// 修飾キーを含まない単一キーは None を返して文字入力を保護する
fn combo_to_tauri_accelerator(combo: &str) -> Option<String> {
    if combo.is_empty() {
        return None;
    }
    let parts: Vec<&str> = combo.split('+').collect();
    let raw_key = *parts.last()?;
    let mut mods: Vec<&str> = Vec::new();
    let mut has_primary_mod = false;

    for &p in &parts[..parts.len() - 1] {
        match p {
            "cmd" => {
                mods.push("CmdOrCtrl");
                has_primary_mod = true;
            }
            "alt" => {
                mods.push("Alt");
                has_primary_mod = true;
            }
            "ctrl" => {
                mods.push("Ctrl");
                has_primary_mod = true;
            }
            "shift" => {
                mods.push("Shift");
            }
            _ => {}
        }
    }

    if !has_primary_mod {
        return None;
    }

    let key = match raw_key {
        "return" => "Enter".to_string(),
        "tab" => "Tab".to_string(),
        "backspace" => "Backspace".to_string(),
        "delete" => "Delete".to_string(),
        "up" => "Up".to_string(),
        "down" => "Down".to_string(),
        "left" => "Left".to_string(),
        "right" => "Right".to_string(),
        "space" => "Space".to_string(),
        "/" => "Slash".to_string(),
        "." => "Period".to_string(),
        "," => "Comma".to_string(),
        "=" => "Equal".to_string(),
        "-" => "Minus".to_string(),
        k if k.len() == 1 => k.to_uppercase(),
        k if k.starts_with('f') && k.len() <= 3 => k.to_uppercase(),
        _ => return None,
    };

    mods.push(&key);
    Some(mods.join("+"))
}

fn format_combo_display(combo: &str) -> String {
    if combo.is_empty() {
        return String::new();
    }
    let is_mac = cfg!(target_os = "macos");
    let parts: Vec<&str> = combo.split('+').collect();
    let mut out = Vec::new();
    for p in parts {
        let s = match p {
            "ctrl" => if is_mac { "⌃" } else { "Ctrl" },
            "alt" => if is_mac { "⌥" } else { "Alt" },
            "shift" => if is_mac { "⇧" } else { "Shift" },
            "cmd" => if is_mac { "⌘" } else { "Ctrl" },
            "return" => if is_mac { "↩" } else { "Enter" },
            "tab" => if is_mac { "⇥" } else { "Tab" },
            "backspace" => if is_mac { "⌫" } else { "Backspace" },
            "delete" => if is_mac { "⌦" } else { "Del" },
            "esc" => if is_mac { "⎋" } else { "Esc" },
            "space" => "Space",
            "up" => "↑",
            "down" => "↓",
            "left" => "←",
            "right" => "→",
            other => {
                out.push(other.to_uppercase());
                continue;
            }
        };
        out.push(s.to_string());
    }
    if is_mac {
        out.join("")
    } else {
        out.join("+")
    }
}

/// ScriptMap 標準ネイティブメニューを構築する（macOS / Windows 両対応）
/// `shoot` が false（会議）のときは、撮影だけで使う項目を入れない
pub fn build_app_menu(app: &AppHandle<Wry>, reg: &MenuRegistry, shoot: bool) -> tauri::Result<Menu<Wry>> {
    let reveal_label = if cfg!(target_os = "macos") {
        "保存データフォルダを Finder で開く"
    } else {
        "保存データフォルダをエクスプローラーで開く"
    };

    // 1. アプリメニュー（macOS のみ）
    #[cfg(target_os = "macos")]
    let app_submenu: Submenu<Wry> = SubmenuBuilder::new(app, "ScriptMap")
        .item(&PredefinedMenuItem::about(app, Some("ScriptMap について"), None)?)
        .separator()
        .item(&reg.register_normal(app, "app.settings", "設定…", Some("CmdOrCtrl+,"))?)
        .separator()
        .item(&PredefinedMenuItem::services(app, Some("サービス"))?)
        .separator()
        .item(&PredefinedMenuItem::hide(app, Some("ScriptMap を隠す"))?)
        .item(&PredefinedMenuItem::hide_others(app, Some("ほかを隠す"))?)
        .item(&PredefinedMenuItem::show_all(app, Some("すべてを表示"))?)
        .separator()
        .item(&PredefinedMenuItem::quit(app, Some("ScriptMap を終了"))?)
        .build()?;

    // 2. ファイルメニュー
    let mut export_builder = SubmenuBuilder::new(app, "書き出し")
        .item(&reg.register_normal(app, "file.export.xmind", "XMind 形式 (.xmind)…", None)?)
        .item(&reg.register_normal(app, "file.export.json", "ScriptMap JSON (.json)…", None)?)
        .separator();
    if shoot {
        export_builder = export_builder
            .item(&reg.register_normal(app, "file.export.report", "撮影進行レポート (.md)…", None)?);
    }
    let export_submenu = export_builder
        .item(&reg.register_normal(app, "file.export.markdown", "Markdown アウトライン (.md)…", None)?)
        .item(&reg.register_normal(app, "file.export.opml", "OPML アウトライン (.opml)…", None)?)
        .separator()
        .item(&reg.register_normal(app, "file.export.transcriptTxt", "文字起こしテキスト (.txt)…", None)?)
        .item(&reg.register_normal(app, "file.export.srt", "SRT 字幕 (.srt)…", None)?)
        .separator()
        .item(&reg.register_normal(app, "file.export.png", "マップ画像 PNG (.png)…", None)?)
        .item(&reg.register_normal(app, "file.export.svg", "マップ画像 SVG (.svg)…", None)?)
        .build()?;

    let mut file_builder = SubmenuBuilder::new(app, "ファイル")
        .item(&reg.register_normal(app, "file.newProject", "新規プロジェクト…", Some("CmdOrCtrl+N"))?)
        .item(&reg.register_normal(app, "file.renameProject", "プロジェクト名を変更…", None)?)
        .item(&reg.register_normal(app, "file.deleteProject", "現在のプロジェクトを削除…", None)?)
        .separator()
        .item(&reg.register_normal(app, "file.createFromUrl", "URL からマップを作成…", None)?)
        .item(&reg.register_normal(app, "file.open", "XMind / JSON を開く…", Some("CmdOrCtrl+O"))?)
        .item(&reg.register_normal(app, "file.importAudio", "音声ファイルから文字起こし…", Some("CmdOrCtrl+Shift+O"))?)
        .item(&reg.register_normal(app, "file.importZoomFolder", "Zoom 個別録音フォルダを取込…", None)?)
        .separator();
    if shoot {
        file_builder = file_builder
            .item(&reg.register_normal(app, "file.editScript", "台本を編集…", Some("CmdOrCtrl+Alt+E"))?);
    }
    file_builder = file_builder
        .item(&reg.register_normal(app, "file.clearTranscript", "文字起こし履歴をクリア…", None)?)
        .separator()
        .item(&reg.register_normal(app, "file.saveNow", "今すぐ保存", Some("CmdOrCtrl+S"))?)
        .item(&reg.register_normal(app, "file.revealDataFolder", reveal_label, None)?)
        .item(&export_submenu);

    #[cfg(not(target_os = "macos"))]
    {
        file_builder = file_builder
            .separator()
            .item(&reg.register_normal(app, "app.settings", "設定…", Some("CmdOrCtrl+,"))?);
    }

    let file_submenu = file_builder
        .separator()
        .item(&PredefinedMenuItem::close_window(app, Some("ウインドウを閉じる"))?)
        .build()?;

    // 3. 編集メニュー（超重要：すべてを選択は WebView 標準 select_all ではなく独自 ID でペイン別配送！）
    let find_submenu = SubmenuBuilder::new(app, "検索")
        .item(&reg.register_normal(app, "find.open", "横断検索…", Some("CmdOrCtrl+F"))?)
        .item(&reg.register_normal(app, "find.openReplace", "検索と置換…", Some("CmdOrCtrl+Alt+R"))?)
        .item(&reg.register_normal(app, "find.next", "次を検索", Some("CmdOrCtrl+G"))?)
        .item(&reg.register_normal(app, "find.prev", "前を検索", Some("CmdOrCtrl+Shift+G"))?)
        .build()?;

    let edit_submenu = SubmenuBuilder::new(app, "編集")
        .item(&reg.register_normal(app, "edit.undo", "取り消す", Some("CmdOrCtrl+Z"))?)
        .item(&reg.register_normal(app, "edit.redo", "やり直す", Some("CmdOrCtrl+Shift+Z"))?)
        .separator()
        .item(&PredefinedMenuItem::cut(app, Some("カット"))?)
        .item(&PredefinedMenuItem::copy(app, Some("コピー"))?)
        .item(&PredefinedMenuItem::paste(app, Some("ペースト"))?)
        .item(&reg.register_normal(app, "node.duplicate", "トピックを複製", Some("CmdOrCtrl+D"))?)
        .item(&reg.register_normal(app, "node.delete", "トピックを削除", None)?)
        .item(&reg.register_normal(app, "edit.selectAll", "すべてを選択", Some("CmdOrCtrl+A"))?)
        .separator()
        .item(&find_submenu)
        .build()?;

    // 4. 会議／進行メニュー
    let mut progress_builder = SubmenuBuilder::new(app, if shoot { "進行" } else { "会議" })
        .item(&reg.register_normal(app, "rec.toggle", "録音を開始", Some("CmdOrCtrl+R"))?)
        .separator()
        .item(&reg.register_check(app, "mode.meeting", "会議の表示", None, !shoot)?)
        .item(&reg.register_check(app, "mode.shoot", "撮影の表示", None, shoot)?)
        .separator();
    if shoot {
        let status_submenu = SubmenuBuilder::new(app, "状態を変更")
            .item(&reg.register_normal(app, "status.todo", "まだ", None)?)
            .item(&reg.register_normal(app, "status.spoken", "済", None)?)
            .build()?;
        progress_builder = progress_builder
            .item(&reg.register_check(app, "mode.toggleRecord", "収録モード", Some("CmdOrCtrl+Shift+R"), false)?)
            .separator()
            .item(&reg.register_normal(app, "cue.quickAdd", "カンペ送信…", Some("CmdOrCtrl+E"))?)
            .item(&reg.register_normal(app, "cue.fromSelection", "選択した発話をカンペ送信", Some("CmdOrCtrl+Shift+E"))?)
            .separator()
            .item(&reg.register_normal(app, "progress.doneNext", "済にして次へ", None)?)
            .item(&reg.register_normal(app, "progress.checkMissed", "まだの話題を順に見る", None)?)
            .item(&reg.register_normal(app, "progress.nextTodo", "次のまだの話題へ", None)?)
            .item(&reg.register_normal(app, "progress.prevTodo", "前のまだの話題へ", None)?)
            .item(&status_submenu)
            .separator();
    } else {
        progress_builder = progress_builder
            .item(&reg.register_normal(app, "minutes.build", "議事録を作る・作り直す", None)?)
            .separator();
    }
    let shoot_submenu = progress_builder
        .item(&reg.register_normal(app, "marker.add", if shoot { "収録マーカーを打つ" } else { "目印を付ける" }, None)?)
        .item(&reg.register_check(app, "follow.toggle", "自動追従", Some("CmdOrCtrl+Alt+F"), true)?)
        .item(&reg.register_check(app, "autoPlace.toggle", "文字起こしをマップへ自動配置", None, false)?)
        .item(&reg.register_check(app, "tidy.toggle", "録音しながら文を整理", None, false)?)
        .item(&reg.register_normal(app, "timer.reset", if shoot { "収録タイマーをリセット" } else { "録音の時計を0に戻す" }, None)?)
        .build()?;

    // 5. マップメニュー
    let mut map_builder = SubmenuBuilder::new(app, "マップ");
    if shoot {
        map_builder = map_builder
            .item(&reg.register_normal(app, "script.addInline", "台本項目を追加", Some("Alt+N"))?);
    }
    map_builder = map_builder
        .item(&reg.register_normal(app, "node.addFloating", "独立トピックを追加", Some("CmdOrCtrl+Shift+N"))?)
        .item(&reg.register_normal(app, "node.addChild", "子トピックを追加", None)?)
        .item(&reg.register_normal(app, "node.addSibling", "直下に兄弟トピックを挿入", None)?)
        .item(&reg.register_normal(app, "node.addSiblingEnd", "兄弟ツリーの末尾に追加", None)?)
        .item(&reg.register_normal(app, "node.detachToFloating", "親から切り離して独立させる", Some("Alt+Shift+D"))?)
        .item(&reg.register_normal(app, "node.edit", "見出しを編集", None)?)
        .separator()
        .item(&reg.register_normal(app, "drop.addDefault", "マップに追加", Some("CmdOrCtrl+Enter"))?)
        .item(&reg.register_normal(app, "drop.addInverted", "要約して追加", Some("CmdOrCtrl+Alt+Enter"))?);
    if shoot {
        map_builder = map_builder
            .item(&reg.register_normal(app, "drop.linkSpoken", "選択トピックを済にして発話とつなげる", Some("CmdOrCtrl+Shift+Enter"))?);
    }
    let map_submenu = map_builder
        .item(&reg.register_normal(app, "inbox.stash", "仮置きトレイへ送る", None)?)
        .item(&reg.register_normal(app, "jump.source", "発話元へジャンプ", Some("CmdOrCtrl+J"))?)
        .separator()
        .item(&reg.register_check(app, "drop.toggleDefaultMode", "追加時に AI 要約を使う", Some("CmdOrCtrl+Alt+A"), false)?)
        .separator()
        .item(&reg.register_normal(app, "node.toggleFold", "ブランチを折りたたみ・展開", Some("Alt+Period"))?)
        .item(&reg.register_normal(app, "node.unfoldAll", "すべて展開", Some("Alt+Shift+Period"))?)
        .item(&reg.register_normal(app, "node.toggleBoundary", "範囲囲みを作成・解除", Some("CmdOrCtrl+B"))?)
        .item(&reg.register_normal(app, "node.addSummary", "サマリー括弧を作成", Some("CmdOrCtrl+Shift+B"))?)
        .item(&reg.register_normal(app, "node.aiSummarizeSelection", "選択トピックを AI で結論まとめ", None)?)
        .item(&reg.register_normal(app, "node.editCallout", "コールアウト注釈を編集…", Some("CmdOrCtrl+Alt+K"))?)
        .separator()
        .item(&reg.register_normal(app, "node.expandNoteToChildren", "補足メモを子ノードに展開", None)?)
        .item(&reg.register_normal(app, "node.expandAllNotesToChildren", "すべての補足メモを子ノードに展開", None)?)
        .separator()
        .item(&reg.register_normal(app, "node.moveUp", "兄弟を上に並べ替え", Some("Alt+Up"))?)
        .item(&reg.register_normal(app, "node.moveDown", "兄弟を下に並べ替え", Some("Alt+Down"))?)
        .item(&reg.register_normal(app, "node.outdent", "1つ上の階層へ上げる", None)?)
        .separator()
        .item(&reg.register_check(app, "view.focusBranch", "この枝に集中（フォーカスモード）", Some("CmdOrCtrl+Shift+F"), false)?)
        .item(&reg.register_normal(app, "map.autoLayout", "マップを自動整列", Some("CmdOrCtrl+Alt+L"))?)
        .build()?;

    // 6. 表示メニュー
    let mut fold_builder = SubmenuBuilder::new(app, "ツリー折りたたみ")
        .item(&reg.register_normal(app, "node.foldLevel1", "第1階層まで折りたたむ", Some("CmdOrCtrl+Alt+1"))?)
        .item(&reg.register_normal(app, "node.foldLevel2", "第2階層まで折りたたむ", Some("CmdOrCtrl+Alt+2"))?)
        .item(&reg.register_normal(app, "node.foldLevel3", "第3階層まで折りたたむ", Some("CmdOrCtrl+Alt+3"))?);
    if shoot {
        fold_builder = fold_builder
            .separator()
            .item(&reg.register_normal(app, "node.foldCompletedBranches", "済んだ枝を折りたたむ", Some("CmdOrCtrl+Alt+D"))?);
    }
    let fold_submenu = fold_builder.build()?;

    let theme_submenu = SubmenuBuilder::new(app, "外観モード")
        .item(&reg.register_check(app, "view.themeLight", "ライト", None, false)?)
        .item(&reg.register_check(app, "view.themeDark", "ダーク", None, false)?)
        .item(&reg.register_check(app, "view.themeSystem", "システムに合わせる（自動）", None, true)?)
        .build()?;

    let mut view_mode_builder = SubmenuBuilder::new(app, "表示ビュー")
        .item(&reg.register_check(app, "view.modeMap", "マップ", Some("Ctrl+1"), true)?)
        .item(&reg.register_check(app, "view.modeOutline", "アウトライン", Some("Ctrl+2"), false)?)
        .item(&reg.register_check(app, "view.modeMatrix", "マトリクス表", Some("Ctrl+3"), false)?);
    if !shoot {
        view_mode_builder = view_mode_builder
            .item(&reg.register_check(app, "view.modeMinutes", "議事録", Some("Ctrl+4"), false)?);
    }
    let view_mode_submenu = view_mode_builder.build()?;

    let mut view_builder = SubmenuBuilder::new(app, "表示")
        .item(&view_mode_submenu)
        .separator();
    if shoot {
        view_builder = view_builder
            .item(&reg.register_check(app, "view.toggleScript", "台本サイドバー", Some("CmdOrCtrl+Ctrl+S"), true)?);
    }
    view_builder = view_builder
        .item(&reg.register_check(app, "view.toggleTranscript", "文字起こしペイン", Some("CmdOrCtrl+Ctrl+T"), true)?)
        .item(&reg.register_check(app, "view.toggleInspector", "ノードの詳細", Some("CmdOrCtrl+I"), false)?)
        .item(&reg.register_normal(app, "view.openAI", "AIに相談", Some("CmdOrCtrl+L"))?)
        .item(&reg.register_normal(app, "view.openHistory", "編集履歴", Some("CmdOrCtrl+Shift+H"))?)
        .item(&reg.register_normal(app, "view.openContext", "前提", None)?)
        .separator();
    if shoot {
        let filter_submenu = SubmenuBuilder::new(app, "表示の絞り込み")
            .item(&reg.register_check(app, "filter.all", "すべて", Some("Alt+0"), true)?)
            .item(&reg.register_check(app, "filter.todo", "まだ", Some("Alt+1"), false)?)
            .item(&reg.register_check(app, "filter.spoken", "済", Some("Alt+2"), false)?)
            .build()?;
        view_builder = view_builder
            .item(&filter_submenu)
            .item(&reg.register_check(app, "view.focusPendingOnly", "まだの話題に集中", Some("Alt+F"), false)?);
    }
    view_builder = view_builder
        .item(&fold_submenu)
        .item(&reg.register_check(app, "view.toggleMinimap", "俯瞰ミニマップ表示切替", Some("CmdOrCtrl+Alt+M"), true)?)
        .separator()
        .item(&reg.register_normal(app, "view.zoomIn", "拡大", Some("CmdOrCtrl+Equal"))?)
        .item(&reg.register_normal(app, "view.zoomOut", "縮小", Some("CmdOrCtrl+Minus"))?)
        .item(&reg.register_normal(app, "view.zoomReset", "実際のサイズ (100%)", Some("CmdOrCtrl+0"))?)
        .item(&reg.register_normal(app, "view.fitAll", "全体を表示", Some("CmdOrCtrl+1"))?)
        .item(&reg.register_normal(app, "view.zoomSelection", "選択トピックにズーム", Some("CmdOrCtrl+2"))?)
        .item(&reg.register_normal(app, "view.home", "中心トピックへ戻る", Some("CmdOrCtrl+3"))?)
        .separator()
        .item(&reg.register_normal(app, "view.toggleTheme", "外観を切り替え", Some("CmdOrCtrl+Shift+L"))?)
        .item(&theme_submenu)
        .separator();
    if shoot {
        view_builder = view_builder
            .item(&reg.register_normal(app, "prompter.toggleOverlay", "カンペ表示（同一ウインドウ）", Some("CmdOrCtrl+Shift+P"))?)
            .item(&reg.register_normal(app, "prompter.openWindow", "カンペを別ウインドウで開く", Some("CmdOrCtrl+Alt+P"))?)
            .separator();
    }
    let view_submenu = view_builder
        .item(&reg.register_normal(app, "app.palette", "コマンドパレット…", Some("CmdOrCtrl+K"))?)
        .separator()
        .item(&PredefinedMenuItem::fullscreen(app, Some("フルスクリーンにする"))?)
        .build()?;

    // 7. ウインドウメニュー
    let mut window_builder = SubmenuBuilder::new(app, "ウインドウ")
        .item(&PredefinedMenuItem::minimize(app, Some("しまう"))?)
        .item(&PredefinedMenuItem::maximize(app, Some("拡大／縮小"))?)
        .separator()
        .item(&reg.register_normal(app, "window.showMain", "メインウインドウ", None)?);
    if shoot {
        window_builder = window_builder
            .item(&reg.register_normal(app, "window.showPrompter", "独立カンペウインドウ", None)?);
    }
    let window_submenu = window_builder
        .item(&reg.register_normal(app, "app.settings", "設定ウインドウ", None)?)
        .build()?;

    // 8. ヘルプメニュー
    let help_submenu = SubmenuBuilder::new(app, "ヘルプ")
        .item(&reg.register_normal(app, "help.shortcuts", "ScriptMap ショートカット一覧", Some("CmdOrCtrl+Slash"))?)
        .build()?;

    #[cfg(target_os = "macos")]
    {
        Menu::with_items(
            app,
            &[
                &app_submenu,
                &file_submenu,
                &edit_submenu,
                &shoot_submenu,
                &map_submenu,
                &view_submenu,
                &window_submenu,
                &help_submenu,
            ],
        )
    }

    #[cfg(not(target_os = "macos"))]
    {
        Menu::with_items(
            app,
            &[
                &file_submenu,
                &edit_submenu,
                &shoot_submenu,
                &map_submenu,
                &view_submenu,
                &window_submenu,
                &help_submenu,
            ],
        )
    }
}
