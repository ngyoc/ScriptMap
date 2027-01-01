// ScriptMap v3.0 — Rust / Tauri v2 バックエンド本体

pub mod ai_harness;
pub mod audio;
pub mod diarizer;
pub mod menu;
pub mod prefs;
pub mod screenshot_runner;
pub mod selftest;
pub mod snapshot;
pub mod storage;
pub mod summarizer;
pub mod system_audio;
pub mod url_fetcher;
pub mod whisper_engine;

use crate::ai_harness::{build_meeting_context_block, AiHarness};
use crate::audio::list_input_devices;
use crate::diarizer::SpeakerProfile;
use crate::menu::{build_app_menu, should_focus_main_window, MenuRegistry};
use crate::snapshot::{capture_webview_png, SnapshotRect};
use crate::prefs::PrefsStore;
use crate::storage::{atomic_write, StorageBridge, StoreLoadResult, SAMPLE_XMIND_BYTES};
use crate::summarizer::{Summarizer, SummaryOptions};
use crate::system_audio::open_system_audio_privacy_settings;
use crate::url_fetcher::{check_urls_safety, fetch_url_contents_impl};
use crate::whisper_engine::{
    cached_model_summary, delete_model_file, download_model_with_progress, list_models_status,
    RecordingOptions, WhisperEngine,
};
use base64::Engine as _;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{
    AppHandle, Emitter, Manager, Theme, WebviewUrl, WebviewWindow, WebviewWindowBuilder, Wry,
};
use tauri_plugin_dialog::{DialogExt, FilePath};
use tokio::sync::oneshot;

/// アプリ全体で共有する状態
pub struct AppState {
    pub storage: StorageBridge,
    pub prefs: PrefsStore,
    pub summarizer: Summarizer,
    pub ai_harness: AiHarness,
    pub whisper: WhisperEngine,
    pub menu_registry: MenuRegistry,
    pub is_web_recording: AtomicBool,
    pub prompter_window_open: AtomicBool,
    pub latest_prompter_state: Mutex<Option<Value>>,
    pub command_catalog: Mutex<Value>,
    pub settings_initial_tab: Mutex<String>,
    pub eval_waiters: Mutex<HashMap<String, oneshot::Sender<Value>>>,
    pub screenshot_mode: bool,
}

impl AppState {
    pub fn new(storage: StorageBridge, screenshot_mode: bool) -> Self {
        let prefs = PrefsStore::new(storage.clone());
        let whisper = WhisperEngine::new(storage.clone());
        Self {
            storage,
            prefs,
            summarizer: Summarizer::new(),
            ai_harness: AiHarness::new(),
            whisper,
            menu_registry: MenuRegistry::new(),
            is_web_recording: AtomicBool::new(false),
            prompter_window_open: AtomicBool::new(false),
            latest_prompter_state: Mutex::new(None),
            command_catalog: Mutex::new(json!([])),
            settings_initial_tab: Mutex::new("general".to_string()),
            eval_waiters: Mutex::new(HashMap::new()),
            screenshot_mode,
        }
    }
}

pub fn current_platform() -> &'static str {
    if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(target_os = "windows") {
        "windows"
    } else {
        "linux"
    }
}

/// メイン窓へネイティブイベントを配送（既存 window.__scriptMapNativeEvent と Tauri Event の両方）
pub fn push_native_event(app: &AppHandle<Wry>, payload: Value) {
    let _ = app.emit("scriptmap:native-event", &payload);
    if let Some(main_win) = app.get_webview_window("main") {
        if let Ok(json_str) = serde_json::to_string(&payload) {
            let safe_json = json_str
                .replace('\u{2028}', "\\u2028")
                .replace('\u{2029}', "\\u2029");
            let js = format!(
                "window.__scriptMapNativeEvent && window.__scriptMapNativeEvent({});",
                safe_json
            );
            let _ = main_win.eval(&js);
        }
    }
}

/// 設定窓へイベントを配送
pub fn push_settings_event(app: &AppHandle<Wry>, payload: Value) {
    let _ = app.emit("scriptmap:settings-event", &payload);
    if let Some(win) = app.get_webview_window("settings") {
        if let Ok(json_str) = serde_json::to_string(&payload) {
            let js = format!(
                "window.__scriptMapSettingsEvent && window.__scriptMapSettingsEvent({});",
                json_str
            );
            let _ = win.eval(&js);
        }
    }
}

/// カンペ窓へ状態を配送
pub fn push_prompter_state_to_window(app: &AppHandle<Wry>, state_val: &Value) {
    if let Some(win) = app.get_webview_window("prompter") {
        if let Ok(json_str) = serde_json::to_string(state_val) {
            let js = format!(
                "window.__prompterUpdate && window.__prompterUpdate({});",
                json_str
            );
            let _ = win.eval(&js);
        }
    }
}

pub fn apply_window_theme(app: &AppHandle<Wry>, mode: &str) {
    let theme = match mode {
        "light" => Some(Theme::Light),
        "dark" => Some(Theme::Dark),
        _ => None,
    };
    if let Some(main_win) = app.get_webview_window("main") {
        let _ = main_win.set_theme(theme);
    }
    if let Some(settings_win) = app.get_webview_window("settings") {
        let _ = settings_win.set_theme(theme);
    }
    // 独立カンペ窓は常にダーク外観を維持
    if let Some(prompter_win) = app.get_webview_window("prompter") {
        let _ = prompter_win.set_theme(Some(Theme::Dark));
    }
}

/// 独立カンペウインドウを開く（既存なら前面へ）
pub fn open_prompter_window_impl(app: &AppHandle<Wry>, state: &AppState) -> Result<(), String> {
    let p = state.prefs.get().prompter;
    state.prompter_window_open.store(true, Ordering::SeqCst);
    if let Some(win) = app.get_webview_window("prompter") {
        let _ = win.set_always_on_top(p.always_on_top);
        let _ = win.show();
        let _ = win.unminimize();
        let _ = win.set_focus();
        push_native_event(app, json!({ "type": "prompterWindowOpened" }));
        if let Some(st) = state.latest_prompter_state.lock().unwrap().clone() {
            push_prompter_state_to_window(app, &st);
        }
        return Ok(());
    }

    let mut builder = WebviewWindowBuilder::new(
        app,
        "prompter",
        WebviewUrl::App("prompter.html".into()),
    )
    .title("カンペ - ScriptMap")
    .inner_size(1120.0, 720.0)
    .min_inner_size(680.0, 420.0)
    .theme(Some(Theme::Dark))
    .always_on_top(p.always_on_top)
    .initialization_script(&format!(
        "window.__isNativePrompterWindow = true; window.__scriptMapPlatform = {:?};",
        current_platform()
    ));

    #[cfg(target_os = "macos")]
    {
        builder = builder.title_bar_style(tauri::TitleBarStyle::Overlay).hidden_title(true);
    }

    let win = match builder.build() {
        Ok(w) => w,
        Err(e) => {
            state.prompter_window_open.store(false, Ordering::SeqCst);
            return Err(format!("独立カンペウインドウの作成に失敗しました: {}", e));
        }
    };

    // 独立カンペ窓を閉じた際にフロント側へ即通知し、保持していた最新 JSON も解放する
    let app_for_close = app.clone();
    win.on_window_event(move |ev| {
        if let tauri::WindowEvent::Destroyed | tauri::WindowEvent::CloseRequested { .. } = ev {
            if let Some(st) = app_for_close.try_state::<Arc<AppState>>() {
                st.prompter_window_open.store(false, Ordering::SeqCst);
                *st.latest_prompter_state.lock().unwrap() = None;
            }
            push_native_event(&app_for_close, json!({ "type": "prompterWindowClosed" }));
        }
    });

    // 指定ディスプレイがあれば移動
    if let Some(ref sid) = p.screen_id {
        if let Ok(monitors) = win.available_monitors() {
            if let Some(target) = monitors.iter().enumerate().find(|(idx, m)| {
                m.name().map(|n| n == sid).unwrap_or(false) || idx.to_string() == *sid
            }) {
                let pos = target.1.position();
                let sz = target.1.size();
                let x = pos.x + ((sz.width as i32 - 1120).max(0) / 2);
                let y = pos.y + ((sz.height as i32 - 720).max(0) / 2);
                let _ = win.set_position(tauri::Position::Physical(tauri::PhysicalPosition { x, y }));
            }
        }
    }

    let _ = win.show();
    let _ = win.set_focus();

    // メイン窓へ独立カンペ窓起動通知と即時状態同期を要求
    push_native_event(app, json!({ "type": "prompterWindowOpened" }));
    if let Some(main_win) = app.get_webview_window("main") {
        let _ = main_win.eval(
            "if (window.__scriptMapApp) { window.__scriptMapApp.setPrompterWindowOpen && window.__scriptMapApp.setPrompterWindowOpen(true); window.__scriptMapApp.pushPrompterState && window.__scriptMapApp.pushPrompterState(true); }",
        );
    }
    Ok(())
}

/// クロスプラットフォーム 6タブ設定ウインドウを開く（Mac / Windows 共通）
pub fn open_settings_window_impl(
    app: &AppHandle<Wry>,
    state: &AppState,
    tab: Option<String>,
) -> Result<(), String> {
    let tab_id = tab.unwrap_or_else(|| "general".to_string());
    *state.settings_initial_tab.lock().unwrap() = tab_id.clone();

    if let Some(win) = app.get_webview_window("settings") {
        let _ = win.show();
        let _ = win.unminimize();
        let _ = win.set_focus();
        push_settings_event(app, json!({ "type": "selectTab", "tab": tab_id }));
        return Ok(());
    }

    let theme_mode = state.prefs.get().general.theme_mode;
    let tauri_theme = match theme_mode.as_str() {
        "light" => Some(Theme::Light),
        "dark" => Some(Theme::Dark),
        _ => None,
    };

    let win = WebviewWindowBuilder::new(
        app,
        "settings",
        WebviewUrl::App("settings.html".into()),
    )
    .title("設定 - ScriptMap")
    .inner_size(760.0, 620.0)
    .min_inner_size(640.0, 500.0)
    .center()
    .theme(tauri_theme)
    .initialization_script(&format!(
        "window.__isNativeSettingsWindow = true; window.__scriptMapPlatform = {:?};",
        current_platform()
    ))
    .build()
    .map_err(|e| format!("設定ウインドウの作成に失敗しました: {}", e))?;

    // 設定窓を閉じたときにマイクテストを確実に停止
    let app_for_close = app.clone();
    win.on_window_event(move |ev| {
        if let tauri::WindowEvent::Destroyed | tauri::WindowEvent::CloseRequested { .. } = ev {
            if let Some(st) = app_for_close.try_state::<Arc<AppState>>() {
                st.whisper.stop_mic_test();
            }
        }
    });

    let _ = win.show();
    let _ = win.set_focus();
    Ok(())
}

fn reveal_path_in_file_manager(path: &std::path::Path) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .args(["-R", path.to_str().unwrap_or(".")])
            .spawn()
            .map_err(|e| format!("Finder の起動に失敗しました: {}", e))?;
        Ok(())
    }
    #[cfg(target_os = "windows")]
    {
        let arg = format!("/select,{}", path.to_string_lossy());
        std::process::Command::new("explorer")
            .arg(arg)
            .spawn()
            .map_err(|e| format!("エクスプローラーの起動に失敗しました: {}", e))?;
        Ok(())
    }
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    {
        let target = if path.is_file() {
            path.parent().unwrap_or(path)
        } else {
            path
        };
        std::process::Command::new("xdg-open")
            .arg(target)
            .spawn()
            .map_err(|e| format!("ファイルマネージャの起動に失敗しました: {}", e))?;
        Ok(())
    }
}

// ==================== Tauri コマンド（統一ディスパッチャ + 個別コマンド） ====================

/// 既存 Swift ブリッジ互換の統一ディスパッチャ：WebUI/native_bridge.js から全アクションを呼べる
#[tauri::command]
async fn scriptmap_invoke(
    app: AppHandle<Wry>,
    window: WebviewWindow,
    state: tauri::State<'_, Arc<AppState>>,
    action: String,
    payload: Option<Value>,
) -> Result<Value, String> {
    let body = payload.unwrap_or_else(|| json!({}));

    match action.as_str() {
        "loadStore" => {
            let prefs_val = state.prefs.to_value();
            let pref_model = state.prefs.get().transcription.whisper_model;
            let mut resp = json!({
                "ok": true,
                "platform": current_platform(),
                "claudeAvailable": state.summarizer.is_claude_available(),
                "whisperModelName": cached_model_summary(&state.storage, &pref_model),
                "dataDir": state.storage.data_dir().to_string_lossy(),
                "prefs": prefs_val,
            });
            match state.storage.load_projects_result() {
                StoreLoadResult::Missing => {
                    resp["loadStatus"] = json!("missing");
                }
                StoreLoadResult::Valid(raw) => {
                    resp["loadStatus"] = json!("valid");
                    if let Ok(parsed) = serde_json::from_str::<Value>(&raw) {
                        resp["data"] = parsed;
                    }
                }
                StoreLoadResult::Invalid(msg) => {
                    resp["loadStatus"] = json!("invalid");
                    resp["loadError"] = json!(msg);
                    resp["recoveryRequired"] = json!(true);
                }
                StoreLoadResult::IoError(msg) => {
                    resp["loadStatus"] = json!("ioError");
                    resp["loadError"] = json!(msg);
                    resp["recoveryRequired"] = json!(true);
                }
            }
            Ok(resp)
        }

        "saveStore" => {
            let Some(json_str) = body.get("json").and_then(|v| v.as_str()) else {
                return Ok(json!({ "ok": false, "error": "json が指定されていません" }));
            };
            let revision = body.get("revision").and_then(|v| v.as_i64());
            let daily_backup = state.prefs.get().general.daily_backup;
            let storage = state.storage.clone();
            let json_owned = json_str.to_string();
            let res = tokio::task::spawn_blocking(move || {
                storage.save_projects_json(&json_owned, revision, daily_backup)
            })
            .await
            .map_err(|e| e.to_string())?;
            match res {
                Ok(applied) => Ok(json!({
                    "ok": true,
                    "applied": applied,
                    "revision": revision.unwrap_or(0)
                })),
                Err(e) => Ok(json!({ "ok": false, "error": e })),
            }
        }

        "loadPrefs" => Ok(json!({
            "ok": true,
            "prefs": state.prefs.to_value(),
            "platform": current_platform(),
            "initialTab": state.settings_initial_tab.lock().unwrap().clone(),
        })),

        "updatePrefs" => {
            // 保存が続けて届いたとき、画面への知らせの順番が入れ替わって古い値へ戻らないようにする
            static PREFS_ORDER: std::sync::Mutex<()> = std::sync::Mutex::new(());
            let _order = PREFS_ORDER.lock().unwrap_or_else(|e| e.into_inner());
            let updated = if let Some(patch) = body.get("patch") {
                state.prefs.merge_patch(patch)?
            } else {
                state.prefs.get()
            };
            apply_window_theme(&app, &updated.general.theme_mode);
            if let Some(prompter_win) = app.get_webview_window("prompter") {
                let _ = prompter_win.set_always_on_top(updated.prompter.always_on_top);
            }
            let prefs_val = serde_json::to_value(&updated).unwrap_or_else(|_| json!({}));
            push_native_event(&app, json!({ "type": "prefsChanged", "prefs": prefs_val }));
            push_settings_event(&app, json!({ "type": "prefsChanged", "prefs": prefs_val }));
            Ok(json!({ "ok": true, "prefs": prefs_val }))
        }

        "resetAllPrefs" => {
            let fresh = state.prefs.reset_all()?;
            apply_window_theme(&app, &fresh.general.theme_mode);
            let prefs_val = serde_json::to_value(&fresh).unwrap_or_else(|_| json!({}));
            push_native_event(&app, json!({ "type": "prefsChanged", "prefs": prefs_val }));
            push_settings_event(&app, json!({ "type": "prefsChanged", "prefs": prefs_val }));
            Ok(json!({ "ok": true, "prefs": prefs_val }))
        }

        "openSettings" => {
            let tab = body.get("tab").and_then(|v| v.as_str()).map(String::from);
            open_settings_window_impl(&app, &state, tab)?;
            Ok(json!({ "ok": true }))
        }

        "openDataFolder" | "revealDataFolder" => {
            let proj = state.storage.projects_file();
            let target = if proj.exists() {
                proj
            } else {
                let dir = state.storage.data_dir();
                let _ = std::fs::create_dir_all(&dir);
                dir
            };
            reveal_path_in_file_manager(&target)?;
            Ok(json!({ "ok": true, "path": target.to_string_lossy() }))
        }

        "getPlatformInfo" => {
            let prefs_snap = state.prefs.get();
            let pref_model = prefs_snap.transcription.whisper_model.clone();
            let detected = AiHarness::detect_engines(&prefs_snap);
            Ok(json!({
                "ok": true,
                "platform": current_platform(),
                "dataDir": state.storage.data_dir().to_string_lossy(),
                "modelsDir": state.storage.models_dir().to_string_lossy(),
                "claudeAvailable": detected.claude_available,
                "claudePath": detected.claude_path,
                "codexAvailable": detected.codex_available,
                "codexPath": detected.codex_path,
                "aiEngines": detected,
                "whisperModelName": cached_model_summary(&state.storage, &pref_model),
            }))
        }

        "detectAiEngines" => {
            // 再検出時は認証エラークールダウンを解除して全エンジンを再評価可能にする
            state.ai_harness.clear_auth_cooldowns();
            let prefs_snap = state.prefs.get();
            let detected = AiHarness::detect_engines(&prefs_snap);
            let mut val = serde_json::to_value(&detected).unwrap_or_else(|_| json!({}));
            if let Some(obj) = val.as_object_mut() {
                obj.insert("ok".to_string(), json!(true));
            }
            Ok(val)
        }

        "runAutoMapStructuring" | "tidyTranscript" | "digestMeetingReference" | "buildMeetingMinutes" => {
            let kind = action.clone();
            let prefs_snap = state.prefs.get();
            let async_event = body
                .get("asyncEvent")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if async_event {
                let op_id = body
                    .get("operationId")
                    .and_then(|v| v.as_str())
                    .map(String::from)
                    .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
                let harness = state.ai_harness.clone();
                let app_bg = app.clone();
                let mut body_bg = body.clone();
                if let Some(obj) = body_bg.as_object_mut() {
                    obj.insert("operationId".to_string(), json!(op_id));
                }
                let op_id_bg = op_id.clone();
                tokio::spawn(async move {
                    let res = match kind.as_str() {
                        "tidyTranscript" => harness.run_tidy(&body_bg, &prefs_snap).await,
                        "digestMeetingReference" => harness.run_reference_digest(&body_bg, &prefs_snap).await,
                        "buildMeetingMinutes" => harness.run_minutes(&body_bg, &prefs_snap).await,
                        _ => harness.run_auto_structure(&body_bg, &prefs_snap).await,
                    };
                    let val = serde_json::to_value(&res).unwrap_or_else(|_| json!({ "ok": false }));
                    push_native_event(
                        &app_bg,
                        json!({
                            "type": "autoMapStructuringResult",
                            "operationId": op_id_bg,
                            "result": val,
                        }),
                    );
                });
                Ok(json!({ "ok": true, "started": true, "operationId": op_id }))
            } else {
                let res = match kind.as_str() {
                    "tidyTranscript" => state.ai_harness.run_tidy(&body, &prefs_snap).await,
                    "digestMeetingReference" => state.ai_harness.run_reference_digest(&body, &prefs_snap).await,
                    "buildMeetingMinutes" => state.ai_harness.run_minutes(&body, &prefs_snap).await,
                    _ => state.ai_harness.run_auto_structure(&body, &prefs_snap).await,
                };
                let val = serde_json::to_value(&res).unwrap_or_else(|_| json!({ "ok": false }));
                Ok(val)
            }
        }

        "runAiHarness" => {
            let prefs_snap = state.prefs.get();
            let async_event = body
                .get("asyncEvent")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if async_event {
                let op_id = body
                    .get("operationId")
                    .and_then(|v| v.as_str())
                    .map(String::from)
                    .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
                let harness = state.ai_harness.clone();
                let app_bg = app.clone();
                let mut body_bg = body.clone();
                if let Some(obj) = body_bg.as_object_mut() {
                    obj.insert("operationId".to_string(), json!(op_id));
                }
                let op_id_bg = op_id.clone();
                tokio::spawn(async move {
                    let res = harness.run(&body_bg, &prefs_snap).await;
                    let val = serde_json::to_value(&res).unwrap_or_else(|_| json!({ "ok": false }));
                    push_native_event(
                        &app_bg,
                        json!({
                            "type": "aiHarnessResult",
                            "operationId": op_id_bg,
                            "result": val,
                        }),
                    );
                });
                Ok(json!({ "ok": true, "started": true, "operationId": op_id }))
            } else {
                let res = state.ai_harness.run(&body, &prefs_snap).await;
                let val = serde_json::to_value(&res).unwrap_or_else(|_| json!({ "ok": false }));
                Ok(val)
            }
        }

        "cancelAiHarness" => {
            if let Some(op_id) = body.get("operationId").and_then(|v| v.as_str()) {
                state.ai_harness.cancel_operation(op_id).await;
            }
            Ok(json!({ "ok": true }))
        }

        "checkUrlSafety" => {
            let urls: Vec<String> = body
                .get("urls")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default();
            let checks = check_urls_safety(urls);
            Ok(json!({ "ok": true, "checks": checks }))
        }

        "fetchUrlContents" => {
            let urls: Vec<String> = body
                .get("urls")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default();
            let items = fetch_url_contents_impl(urls).await;
            Ok(json!({ "ok": true, "items": items }))
        }

        "pickReferenceDir" => {
            let (tx, rx) = oneshot::channel::<Option<FilePath>>();
            app.dialog()
                .file()
                .set_title("AI が参照する資料フォルダを選択")
                .pick_folder(move |picked| {
                    let _ = tx.send(picked);
                });
            let picked = rx.await.ok().flatten();
            let Some(folder_path) = picked else {
                return Ok(json!({ "ok": true, "cancelled": true }));
            };
            let path = match folder_path.into_path() {
                Ok(p) => p,
                Err(_) => return Ok(json!({ "ok": false, "error": "フォルダパスを取得できませんでした" })),
            };
            let info = tokio::task::spawn_blocking(move || AiHarness::inspect_reference_dir(&path))
                .await
                .map_err(|e| e.to_string())?;
            let mut val = serde_json::to_value(&info).unwrap_or_else(|_| json!({}));
            if let Some(obj) = val.as_object_mut() {
                obj.insert("ok".to_string(), json!(true));
            }
            Ok(val)
        }

        "inspectReferenceDir" => {
            let dir_str = body.get("path").and_then(|v| v.as_str()).unwrap_or("").trim();
            if dir_str.is_empty() {
                return Ok(json!({ "ok": true, "exists": false, "fileCount": 0, "totalBytes": 0, "files": [] }));
            }
            let path = PathBuf::from(dir_str);
            let info = tokio::task::spawn_blocking(move || AiHarness::inspect_reference_dir(&path))
                .await
                .map_err(|e| e.to_string())?;
            let mut val = serde_json::to_value(&info).unwrap_or_else(|_| json!({}));
            if let Some(obj) = val.as_object_mut() {
                obj.insert("ok".to_string(), json!(true));
            }
            Ok(val)
        }

        "listMonitors" => {
            let monitors = window
                .available_monitors()
                .unwrap_or_default()
                .into_iter()
                .enumerate()
                .map(|(idx, m)| {
                    let name = m
                        .name()
                        .cloned()
                        .unwrap_or_else(|| format!("ディスプレイ {}", idx + 1));
                    let sz = m.size();
                    json!({
                        "id": name,
                        "title": format!("{} ({}×{})", name, sz.width, sz.height),
                    })
                })
                .collect::<Vec<_>>();
            Ok(json!({ "ok": true, "monitors": monitors }))
        }

        "listInputDevices" => {
            let devices = tokio::task::spawn_blocking(list_input_devices)
                .await
                .unwrap_or_default();
            Ok(json!({ "ok": true, "devices": devices }))
        }

        "listWhisperModels" => {
            let storage = state.storage.clone();
            let models = tokio::task::spawn_blocking(move || list_models_status(&storage))
                .await
                .unwrap_or_default();
            Ok(json!({
                "ok": true,
                "models": models,
                "modelsDir": state.storage.models_dir().to_string_lossy(),
            }))
        }

        "downloadWhisperModel" => {
            let filename = body
                .get("filename")
                .and_then(|v| v.as_str())
                .unwrap_or("ggml-large-v3-turbo-q5_0.bin")
                .to_string();
            let storage = state.storage.clone();
            let app_cb = app.clone();
            let fn_cb = filename.clone();
            let path = download_model_with_progress(&storage, &filename, move |progress, downloaded, total| {
                let ev = json!({
                    "type": "whisperModelDownloadProgress",
                    "filename": fn_cb,
                    "progress": progress,
                    "downloadedBytes": downloaded,
                    "totalBytes": total,
                });
                push_settings_event(&app_cb, ev.clone());
                push_native_event(&app_cb, ev);
            })
            .await?;

            let models = list_models_status(&state.storage);
            Ok(json!({
                "ok": true,
                "filename": filename,
                "path": path.to_string_lossy(),
                "models": models,
            }))
        }

        "deleteWhisperModel" => {
            let filename = body
                .get("filename")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let freed = delete_model_file(&state.storage, &filename)?;
            let models = list_models_status(&state.storage);
            Ok(json!({
                "ok": true,
                "freedBytes": freed,
                "models": models,
            }))
        }

        "startMicTest" => {
            let device_uid = body
                .get("deviceUID")
                .and_then(|v| v.as_str())
                .map(String::from)
                .or_else(|| state.prefs.get().transcription.input_device_uid);
            let app_cb = app.clone();
            state.whisper.start_mic_test(device_uid, move |frame| {
                push_settings_event(
                    &app_cb,
                    json!({
                        "type": "audioLevel",
                        "level": frame.level,
                        "rms": frame.rms,
                        "peak": frame.peak,
                        "bands": frame.bands,
                        "silenceSec": frame.silence_sec,
                    }),
                );
            })?;
            Ok(json!({ "ok": true }))
        }

        "stopMicTest" => {
            state.whisper.stop_mic_test();
            Ok(json!({ "ok": true }))
        }

        "summarize" => {
            let text = body.get("text").and_then(|v| v.as_str()).unwrap_or("");
            let s_prefs = state.prefs.get().summary;
            let engine_raw = body
                .get("engine")
                .and_then(|v| v.as_str())
                .map(String::from)
                .unwrap_or_else(|| s_prefs.engine.clone());
            let model_raw = body
                .get("model")
                .and_then(|v| v.as_str())
                .map(String::from)
                .unwrap_or_else(|| {
                    if engine_raw == "claude-haiku" {
                        "haiku".to_string()
                    } else {
                        "sonnet".to_string()
                    }
                });
            let opts = SummaryOptions {
                engine: engine_raw,
                model: model_raw,
                max_chars: body
                    .get("maxChars")
                    .and_then(|v| v.as_i64())
                    .map(|v| v as i32)
                    .unwrap_or(s_prefs.max_chars),
                min_chars: body
                    .get("minChars")
                    .and_then(|v| v.as_i64())
                    .map(|v| v as i32)
                    .unwrap_or(s_prefs.min_chars()),
                style: body
                    .get("style")
                    .and_then(|v| v.as_str())
                    .map(String::from)
                    .unwrap_or(s_prefs.style),
                custom_instruction: body
                    .get("customInstruction")
                    .and_then(|v| v.as_str())
                    .map(String::from)
                    .unwrap_or(s_prefs.custom_instruction),
                timeout_sec: body
                    .get("timeoutSec")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(s_prefs.timeout_sec.max(5) as u64),
                fallback_to_local: body
                    .get("fallbackToLocal")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(s_prefs.fallback_to_local),
                operation_id: body
                    .get("operationId")
                    .and_then(|v| v.as_str())
                    .map(String::from),
                anthropic_api_key: s_prefs.anthropic_api_key,
                openai_api_key: s_prefs.openai_api_key,
                api_model: s_prefs.api_model,
                context_block: build_meeting_context_block(&body, 600),
            };
            let async_event = body
                .get("asyncEvent")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if async_event {
                let op_id = opts
                    .operation_id
                    .clone()
                    .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
                let text_owned = text.to_string();
                let summarizer = state.summarizer.clone();
                let app_bg = app.clone();
                let op_id_bg = op_id.clone();
                tokio::spawn(async move {
                    let res = summarizer.summarize(&text_owned, opts).await;
                    push_native_event(
                        &app_bg,
                        json!({
                            "type": "summarizeResult",
                            "operationId": op_id_bg,
                            "result": {
                                "ok": true,
                                "summary": res.summary,
                                "engine": res.engine,
                                "state": res.state,
                                "errorMessage": res.error_message,
                            }
                        }),
                    );
                });
                Ok(json!({ "ok": true, "started": true, "operationId": op_id }))
            } else {
                let res = state.summarizer.summarize(text, opts).await;
                Ok(json!({
                    "ok": true,
                    "summary": res.summary,
                    "engine": res.engine,
                    "state": res.state,
                    "errorMessage": res.error_message,
                }))
            }
        }

        "cancelSummary" => {
            if let Some(op_id) = body.get("operationId").and_then(|v| v.as_str()) {
                state.summarizer.cancel_operation(op_id).await;
            }
            Ok(json!({ "ok": true }))
        }

        "startRecording" => {
            let t_prefs = state.prefs.get().transcription;
            let session_id = body
                .get("sessionId")
                .and_then(|v| v.as_str())
                .map(String::from)
                .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
            let recording_mode = body
                .get("recordingMode")
                .and_then(|v| v.as_str())
                .map(String::from)
                .unwrap_or_else(|| t_prefs.recording_mode.clone());
            let self_speaker_name = body
                .get("selfSpeakerName")
                .and_then(|v| v.as_str())
                .map(String::from)
                .unwrap_or_else(|| t_prefs.self_speaker_name.clone());
            let diarize_speakers = body
                .get("diarizeSpeakers")
                .and_then(|v| v.as_bool())
                .unwrap_or(t_prefs.diarize_speakers);
            let diarize_sensitivity = body
                .get("diarizeSensitivity")
                .and_then(|v| v.as_str())
                .map(String::from)
                .unwrap_or_else(|| t_prefs.diarize_sensitivity.clone());
            let speaker_profiles: Vec<SpeakerProfile> = body
                .get("speakerProfiles")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            let context_prompt = body
                .get("contextPrompt")
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());

            let opts = RecordingOptions {
                device_uid: body
                    .get("deviceUID")
                    .and_then(|v| v.as_str())
                    .map(String::from)
                    .or(t_prefs.input_device_uid.clone()),
                threshold: t_prefs.rms_threshold(),
                silence_sec: body
                    .get("silenceSec")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(t_prefs.silence_sec),
                max_chunk_sec: body
                    .get("maxChunkSec")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(t_prefs.max_chunk_sec as f64),
                unload_model_on_stop: t_prefs.unload_model_on_stop,
                model_filename: t_prefs.whisper_model.clone(),
                project_id: body
                    .get("projectId")
                    .and_then(|v| v.as_str())
                    .map(String::from),
                session_id: session_id.clone(),
                recording_mode,
                self_speaker_name,
                diarize_speakers,
                diarize_sensitivity,
                speaker_profiles,
                context_prompt,
                mic_muted: body.get("micMuted").and_then(|v| v.as_bool()).unwrap_or(false),
                system_muted: body.get("systemMuted").and_then(|v| v.as_bool()).unwrap_or(false),
            };

            let app_st = app.clone();
            let app_lv = app.clone();
            let app_tr = app.clone();
            match state
                .whisper
                .start_recording(
                    opts,
                    move |ev| {
                        push_native_event(
                            &app_st,
                            json!({
                                "type": "whisperState",
                                "state": ev.state,
                                "message": ev.message,
                                "progress": ev.progress,
                                "modelName": ev.model_name,
                                "projectId": ev.project_id,
                                "sessionId": ev.session_id,
                                "needsSystemAudioPermission": ev.needs_system_audio_permission,
                                "systemAudio": ev.system_audio,
                            }),
                        );
                    },
                    move |frame| {
                        let ev = json!({
                            "type": "audioLevel",
                            "level": frame.level,
                            "rms": frame.rms,
                            "peak": frame.peak,
                            "bands": frame.bands,
                            "silenceSec": frame.silence_sec,
                            "systemLevel": frame.system_level,
                            "systemSilenceSec": frame.system_silence_sec,
                        });
                        push_native_event(&app_lv, ev.clone());
                        push_settings_event(&app_lv, ev);
                    },
                    move |ev| {
                        push_native_event(
                            &app_tr,
                            json!({
                                "type": "transcript",
                                "text": ev.text,
                                "speaker": ev.speaker,
                                "speakerId": ev.speaker_id,
                                "channel": ev.channel,
                                "chunkStartSec": ev.chunk_start_sec,
                                "chunkEndSec": ev.chunk_end_sec,
                                "projectId": ev.project_id,
                                "sessionId": ev.session_id,
                                "speakerProfile": ev.speaker_profile,
                            }),
                        );
                    },
                )
                .await
            {
                Ok(_) => {
                    state.is_web_recording.store(true, Ordering::SeqCst);
                    Ok(json!({ "ok": true, "state": "recording", "sessionId": session_id }))
                }
                Err(e) if e == "CANCELLED" => {
                    state.is_web_recording.store(false, Ordering::SeqCst);
                    Ok(json!({ "ok": true, "state": "cancelled", "sessionId": session_id }))
                }
                Err(e) => {
                    state.is_web_recording.store(false, Ordering::SeqCst);
                    push_native_event(
                        &app,
                        json!({
                            "type": "whisperState",
                            "state": "error",
                            "message": e,
                        }),
                    );
                    Ok(json!({ "ok": false, "error": e }))
                }
            }
        }

        "stopRecording" => {
            let app_st = app.clone();
            state
                .whisper
                .stop_recording(move |ev| {
                    push_native_event(
                        &app_st,
                        json!({
                            "type": "whisperState",
                            "state": ev.state,
                            "message": ev.message,
                            "projectId": ev.project_id,
                            "sessionId": ev.session_id,
                        }),
                    );
                })
                .await;
            state.is_web_recording.store(false, Ordering::SeqCst);
            Ok(json!({ "ok": true }))
        }

        "setRecordingState" => {
            if let Some(rec) = body.get("isRecording").and_then(|v| v.as_bool()) {
                state.is_web_recording.store(rec, Ordering::SeqCst);
            }
            Ok(json!({ "ok": true }))
        }

        "setContextPrompt" => {
            let prompt = body
                .get("contextPrompt")
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            state.whisper.set_context_prompt(prompt);
            Ok(json!({ "ok": true }))
        }

        "setChannelMute" => {
            let channel = body.get("channel").and_then(|v| v.as_str()).unwrap_or("");
            let muted = body.get("muted").and_then(|v| v.as_bool()).unwrap_or(false);
            let ok = state.whisper.set_channel_mute(channel, muted);
            Ok(json!({ "ok": ok, "channel": channel, "muted": muted }))
        }

        "updateSpeakerProfile" => {
            let speaker_id = body
                .get("speakerId")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let name = body.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let updated = state.whisper.rename_active_speaker(speaker_id, name);
            Ok(json!({ "ok": true, "updatedActiveSession": updated }))
        }

        "openSystemAudioSettings" => {
            open_system_audio_privacy_settings()?;
            Ok(json!({ "ok": true }))
        }

        "importAudioFile" => {
            let project_id = body
                .get("projectId")
                .and_then(|v| v.as_str())
                .map(String::from);
            let seed_profiles: Vec<SpeakerProfile> = body
                .get("speakerProfiles")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            let context_prompt = body
                .get("contextPrompt")
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            let (tx, rx) = oneshot::channel::<Option<FilePath>>();
            app.dialog()
                .file()
                .set_title("文字起こしする音声ファイルを選択（WAV / M4A / MP3）")
                .add_filter("音声ファイル", &["wav", "mp3", "m4a", "aac", "aiff", "flac", "ogg"])
                .pick_file(move |picked| {
                    let _ = tx.send(picked);
                });

            let picked = rx.await.ok().flatten();
            let Some(file_path) = picked else {
                return Ok(json!({ "ok": true, "cancelled": true }));
            };
            let path: PathBuf = match file_path.into_path() {
                Ok(p) => p,
                Err(_) => return Ok(json!({ "ok": false, "error": "ファイルパスの取得に失敗しました" })),
            };
            let filename = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("audio")
                .to_string();

            let t_prefs = state.prefs.get().transcription;
            let whisper = state.whisper.clone();
            let app_bg = app.clone();
            let fn_bg = filename.clone();

            tokio::spawn(async move {
                push_native_event(
                    &app_bg,
                    json!({
                        "type": "audioImportProgress",
                        "progress": 0.0,
                        "message": format!("音声ファイル「{}」を準備中…", fn_bg),
                        "filename": fn_bg,
                    }),
                );

                let app_p = app_bg.clone();
                let fn_p = fn_bg.clone();
                let app_s = app_bg.clone();
                let pid_s = project_id.clone();

                let res = whisper
                    .transcribe_audio_file_diarized(
                        path,
                        t_prefs.whisper_model,
                        16.0,
                        t_prefs.diarize_speakers,
                        t_prefs.diarize_sensitivity,
                        seed_profiles,
                        context_prompt,
                        t_prefs.unload_model_on_stop,
                        move |prog, msg| {
                            push_native_event(
                                &app_p,
                                json!({
                                    "type": "audioImportProgress",
                                    "progress": prog,
                                    "message": msg,
                                    "filename": fn_p,
                                }),
                            );
                        },
                        move |text, speaker, speaker_id, profile, start_sec, end_sec| {
                            push_native_event(
                                &app_s,
                                json!({
                                    "type": "audioImportSegment",
                                    "text": text,
                                    "speaker": speaker,
                                    "speakerId": speaker_id,
                                    "speakerProfile": profile,
                                    "channel": "file",
                                    "chunkStartSec": start_sec,
                                    "chunkEndSec": end_sec,
                                    "projectId": pid_s,
                                }),
                            );
                        },
                    )
                    .await;

                match res {
                    Ok((_, count, _)) => {
                        push_native_event(
                            &app_bg,
                            json!({
                                "type": "audioImportDone",
                                "ok": true,
                                "filename": fn_bg,
                                "segmentsCount": count,
                            }),
                        );
                    }
                    Err(e) if e == "CANCELLED" => {
                        push_native_event(
                            &app_bg,
                            json!({
                                "type": "audioImportDone",
                                "ok": false,
                                "cancelled": true,
                                "filename": fn_bg,
                            }),
                        );
                    }
                    Err(e) => {
                        push_native_event(
                            &app_bg,
                            json!({
                                "type": "audioImportDone",
                                "ok": false,
                                "error": e,
                                "filename": fn_bg,
                            }),
                        );
                    }
                }
            });

            Ok(json!({ "ok": true, "started": true, "filename": filename }))
        }

        "importZoomFolder" => {
            let project_id = body
                .get("projectId")
                .and_then(|v| v.as_str())
                .map(String::from);
            let context_prompt = body
                .get("contextPrompt")
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            let audio_exts = ["wav", "mp3", "m4a", "aac", "aiff", "flac", "ogg"];

            let mut target_paths: Vec<PathBuf> = Vec::new();
            let mut folder_label = "Zoom 個別録音".to_string();

            // テスト・自動呼出用の直接パス指定にも対応
            if let Some(arr) = body.get("paths").and_then(|v| v.as_array()) {
                for v in arr {
                    if let Some(s) = v.as_str() {
                        let p = PathBuf::from(s);
                        if p.is_file() {
                            target_paths.push(p);
                        }
                    }
                }
            } else {
                let (tx, rx) = oneshot::channel::<Option<FilePath>>();
                app.dialog()
                    .file()
                    .set_title("Zoom の話者別個別録音フォルダ（Audio Record 等）を選択")
                    .pick_folder(move |picked| {
                        let _ = tx.send(picked);
                    });

                let picked = rx.await.ok().flatten();
                let Some(folder_path) = picked else {
                    return Ok(json!({ "ok": true, "cancelled": true }));
                };
                let dir = match folder_path.into_path() {
                    Ok(p) => p,
                    Err(_) => return Ok(json!({ "ok": false, "error": "フォルダパスの取得に失敗しました" })),
                };
                if let Some(name) = dir.file_name().and_then(|s| s.to_str()) {
                    folder_label = name.to_string();
                }

                // フォルダ直下および Zoom 標準の Audio Record サブフォルダ内から音声ファイルを収集
                let mut scan_dirs = vec![dir.clone()];
                let audio_record_sub = dir.join("Audio Record");
                if audio_record_sub.is_dir() {
                    scan_dirs.push(audio_record_sub);
                }
                for sd in scan_dirs {
                    if let Ok(entries) = std::fs::read_dir(&sd) {
                        for entry in entries.flatten() {
                            let p = entry.path();
                            if !p.is_file() {
                                continue;
                            }
                            let fname = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
                            if fname.starts_with('.') {
                                continue;
                            }
                            let ext = p
                                .extension()
                                .and_then(|s| s.to_str())
                                .unwrap_or("")
                                .to_lowercase();
                            if audio_exts.contains(&ext.as_str()) {
                                target_paths.push(p);
                            }
                        }
                    }
                }
                target_paths.sort();
            }

            if target_paths.is_empty() {
                return Ok(json!({
                    "ok": false,
                    "error": "選択されたフォルダ内に取り込み可能な音声ファイル（.m4a / .wav / .mp3 等）が見つかりませんでした"
                }));
            }

            let track_count = target_paths.len();
            let t_prefs = state.prefs.get().transcription;
            let whisper = state.whisper.clone();
            let app_bg = app.clone();
            let label_bg = folder_label.clone();

            tokio::spawn(async move {
                push_native_event(
                    &app_bg,
                    json!({
                        "type": "audioImportProgress",
                        "progress": 0.02,
                        "message": format!("Zoom 個別録音「{}」（{}トラック）を準備中…", label_bg, track_count),
                        "filename": label_bg,
                    }),
                );

                let app_p = app_bg.clone();
                let label_p = label_bg.clone();
                let res = whisper
                    .transcribe_zoom_tracks(
                        target_paths,
                        t_prefs.whisper_model,
                        12.0,
                        context_prompt,
                        true,
                        move |prog, msg| {
                            push_native_event(
                                &app_p,
                                json!({
                                    "type": "audioImportProgress",
                                    "progress": prog,
                                    "message": msg,
                                    "filename": label_p,
                                }),
                            );
                        },
                    )
                    .await;

                match res {
                    Ok((_, segments, speakers)) => {
                        push_native_event(
                            &app_bg,
                            json!({
                                "type": "zoomImportDone",
                                "ok": true,
                                "folderName": label_bg,
                                "projectId": project_id,
                                "speakers": speakers,
                                "segments": segments,
                                "segmentsCount": segments.len(),
                            }),
                        );
                    }
                    Err(e) if e == "CANCELLED" => {
                        push_native_event(
                            &app_bg,
                            json!({
                                "type": "zoomImportDone",
                                "ok": false,
                                "cancelled": true,
                                "folderName": label_bg,
                            }),
                        );
                    }
                    Err(e) => {
                        push_native_event(
                            &app_bg,
                            json!({
                                "type": "zoomImportDone",
                                "ok": false,
                                "error": e,
                                "folderName": label_bg,
                            }),
                        );
                    }
                }
            });

            Ok(json!({
                "ok": true,
                "started": true,
                "folderName": folder_label,
                "trackCount": track_count,
            }))
        }

        "cancelAudioImport" => {
            state.whisper.cancel_file_import();
            Ok(json!({ "ok": true }))
        }

        "loadSampleXMind" => {
            let b64 = base64::engine::general_purpose::STANDARD.encode(SAMPLE_XMIND_BYTES);
            Ok(json!({ "ok": true, "base64": b64 }))
        }

        "openXMindFile" | "openImportFile" => {
            let allow_json = action == "openImportFile"
                || body.get("allowJson").and_then(|v| v.as_bool()).unwrap_or(false);
            let title = if allow_json {
                "XMind（.xmind）または ScriptMap JSON（.json）を選択"
            } else {
                "XMind（.xmind）ファイルを選択"
            };
            let (tx, rx) = oneshot::channel::<Option<FilePath>>();
            let mut dialog = app.dialog().file().set_title(title);
            if allow_json {
                dialog = dialog.add_filter("XMind / ScriptMap JSON", &["xmind", "json", "zip"]);
            } else {
                dialog = dialog.add_filter("XMind", &["xmind", "zip"]);
            }
            dialog.pick_file(move |picked| {
                let _ = tx.send(picked);
            });

            let picked = rx.await.ok().flatten();
            let Some(file_path) = picked else {
                return Ok(json!({ "ok": true, "cancelled": true }));
            };
            let path = match file_path.into_path() {
                Ok(p) => p,
                Err(_) => return Ok(json!({ "ok": false, "error": "ファイルパスを取得できませんでした" })),
            };
            let bytes = std::fs::read(&path)
                .map_err(|e| format!("ファイルの読み込みに失敗しました: {}", e))?;
            let filename = path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("import")
                .to_string();
            let ext = path
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_lowercase();
            let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
            Ok(json!({
                "ok": true,
                "filename": filename,
                "ext": ext,
                "base64": b64,
            }))
        }

        "saveFile" => {
            let filename = body
                .get("filename")
                .and_then(|v| v.as_str())
                .unwrap_or("ScriptMap_export.xmind")
                .to_string();
            let b64 = body.get("base64").and_then(|v| v.as_str()).unwrap_or("");
            let data = base64::engine::general_purpose::STANDARD
                .decode(b64)
                .map_err(|_| "ファイルデータのデコードに失敗しました".to_string())?;
            save_bytes_with_dialog(&app, &filename, &data).await
        }

        "exportCanvasPng" => {
            let filename = body
                .get("filename")
                .and_then(|v| v.as_str())
                .unwrap_or("ScriptMap.png")
                .to_string();
            let rect = body.get("rect").and_then(|r| {
                Some(SnapshotRect {
                    x: r.get("x")?.as_f64()?,
                    y: r.get("y")?.as_f64()?,
                    width: r.get("width")?.as_f64()?,
                    height: r.get("height")?.as_f64()?,
                })
            });
            let Some(main_win) = app.get_webview_window("main") else {
                return Ok(json!({ "ok": false, "error": "メインウインドウが見つかりません" }));
            };
            match capture_webview_png(&main_win, rect).await {
                Ok(png_bytes) => save_bytes_with_dialog(&app, &filename, &png_bytes).await,
                Err(e) => Ok(json!({ "ok": false, "error": e })),
            }
        }

        "openPrompterWindow" => {
            open_prompter_window_impl(&app, &state)?;
            Ok(json!({ "ok": true }))
        }

        "closePrompterWindow" => {
            state.prompter_window_open.store(false, Ordering::SeqCst);
            *state.latest_prompter_state.lock().unwrap() = None;
            if let Some(win) = app.get_webview_window("prompter") {
                let _ = win.close();
            }
            push_native_event(&app, json!({ "type": "prompterWindowClosed" }));
            Ok(json!({ "ok": true }))
        }

        "prompterState" => {
            let is_open = state.prompter_window_open.load(Ordering::SeqCst)
                || app.get_webview_window("prompter").is_some();
            if is_open {
                if let Some(st) = body.get("state") {
                    *state.latest_prompter_state.lock().unwrap() = Some(st.clone());
                    push_prompter_state_to_window(&app, st);
                }
            } else {
                // カンペ窓未起動時は古い巨大 JSON をメモリ保持し続けない
                *state.latest_prompter_state.lock().unwrap() = None;
            }
            Ok(json!({ "ok": true }))
        }

        "getLatestPrompterState" => {
            let st = state.latest_prompter_state.lock().unwrap().clone();
            Ok(json!({ "ok": true, "state": st }))
        }

        "prompterAction" => {
            if body.get("prompterAction").and_then(|v| v.as_str()) == Some("startWindowDrag")
                || body.get("action").and_then(|v| v.as_str()) == Some("startWindowDrag")
            {
                let _ = window.start_dragging();
                return Ok(json!({ "ok": true }));
            }
            push_native_event(&app, json!({ "type": "prompterAction", "payload": body }));
            Ok(json!({ "ok": true }))
        }

        "syncCommandCatalog" => {
            if let Some(list) = body.get("commands") {
                *state.command_catalog.lock().unwrap() = list.clone();
                push_settings_event(&app, json!({ "type": "commandCatalog", "commands": list }));
            }
            Ok(json!({ "ok": true }))
        }

        "getCommandCatalog" => {
            let list = state.command_catalog.lock().unwrap().clone();
            Ok(json!({ "ok": true, "commands": list }))
        }

        "setMenuState" => {
            // メニューの作り直しと更新が入れ違わないよう、どちらもメインスレッドで順に行う
            let app_menu = app.clone();
            let reg = state.menu_registry.clone();
            let _ = app.run_on_main_thread(move || {
                if let Some(mode) = body.get("workMode").and_then(|v| v.as_str()) {
                    reg.clear();
                    match build_app_menu(&app_menu, &reg, mode == "shoot") {
                        Ok(menu) => {
                            let _ = app_menu.set_menu(menu);
                        }
                        Err(e) => eprintln!("メニューを作り直せませんでした: {e}"),
                    }
                }
                reg.apply_state(&body);
            });
            Ok(json!({ "ok": true }))
        }

        "startWindowDrag" => {
            let _ = window.start_dragging();
            Ok(json!({ "ok": true }))
        }

        "setAppearance" => {
            let mode = body
                .get("mode")
                .and_then(|v| v.as_str())
                .unwrap_or("system");
            apply_window_theme(&app, mode);
            Ok(json!({ "ok": true, "mode": mode }))
        }

        _ => Ok(json!({ "ok": false, "error": format!("未知のアクション: {}", action) })),
    }
}

async fn save_bytes_with_dialog(
    app: &AppHandle<Wry>,
    filename: &str,
    bytes: &[u8],
) -> Result<Value, String> {
    let (tx, rx) = oneshot::channel::<Option<FilePath>>();
    let mut dialog = app
        .dialog()
        .file()
        .set_title("ファイルを書き出し")
        .set_file_name(filename);
    if let Some(dl) = dirs::download_dir() {
        dialog = dialog.set_directory(dl);
    }
    dialog.save_file(move |picked| {
        let _ = tx.send(picked);
    });
    let picked = rx.await.ok().flatten();
    let Some(file_path) = picked else {
        return Ok(json!({ "ok": true, "cancelled": true }));
    };
    let path = match file_path.into_path() {
        Ok(p) => p,
        Err(_) => return Ok(json!({ "ok": false, "error": "保存先パスを取得できませんでした" })),
    };
    atomic_write(&path, bytes).map_err(|e| format!("保存に失敗しました: {}", e))?;
    Ok(json!({ "ok": true, "path": path.to_string_lossy() }))
}

/// URL コンテンツを5層セキュリティ防御付きで並列取得する独立 Tauri コマンド（最大3件・15秒タイムアウト）
#[tauri::command]
async fn fetch_url_contents(urls: Vec<String>) -> Result<Value, String> {
    let items = fetch_url_contents_impl(urls).await;
    Ok(json!({ "ok": true, "items": items }))
}

/// URL の安全性を事前検査する独立 Tauri コマンド（ブロック・要注意・安全判定）
#[tauri::command]
fn check_url_safety(urls: Vec<String>) -> Result<Value, String> {
    let checks = check_urls_safety(urls);
    Ok(json!({ "ok": true, "checks": checks }))
}

/// ローカル AI エンジン（claude / codex CLI ＆ 設定済み API キー）を自動検出する独立 Tauri コマンド
#[tauri::command]
fn detect_ai_engines(state: tauri::State<'_, Arc<AppState>>) -> Result<Value, String> {
    let prefs_snap = state.prefs.get();
    let detected = AiHarness::detect_engines(&prefs_snap);
    let mut val = serde_json::to_value(&detected).map_err(|e| e.to_string())?;
    if let Some(obj) = val.as_object_mut() {
        obj.insert("ok".to_string(), json!(true));
    }
    Ok(val)
}

/// --screenshot 自動検証ランナーが JS の非同期戻り値を Rust へ返すための内部コマンド
#[tauri::command]
fn screenshot_report_result(
    state: tauri::State<'_, Arc<AppState>>,
    id: String,
    value: Value,
) {
    if let Some(tx) = state.eval_waiters.lock().unwrap().remove(&id) {
        let _ = tx.send(value);
    }
}

/// メニュー項目イベントのルーティング（⌘A/Ctrl+A ペイン別全選択を含む）
fn handle_menu_event(app: &AppHandle<Wry>, id: &str) {
    let Some(state) = app.try_state::<Arc<AppState>>() else {
        return;
    };

    match id {
        "app.settings" => {
            let _ = open_settings_window_impl(app, &state, None);
            return;
        }
        "prompter.openWindow" | "window.showPrompter" => {
            let _ = open_prompter_window_impl(app, &state);
            return;
        }
        "window.showMain" => {
            if let Some(main_win) = app.get_webview_window("main") {
                let _ = main_win.show();
                let _ = main_win.unminimize();
                let _ = main_win.set_focus();
            }
            return;
        }
        // v2.2.0 仕様完全継承: すべてを選択 (⌘A / Ctrl+A) をフォーカス中ウインドウ＆ペインへ配送
        "edit.selectAll" => {
            if let Some(settings_win) = app.get_webview_window("settings") {
                if settings_win.is_focused().unwrap_or(false) {
                    let _ = settings_win.eval(
                        "(function(){ var el = document.activeElement; if (el && typeof el.select === 'function') el.select(); })();",
                    );
                    return;
                }
            }
            if let Some(prompter_win) = app.get_webview_window("prompter") {
                if prompter_win.is_focused().unwrap_or(false) {
                    return;
                }
            }
            if let Some(main_win) = app.get_webview_window("main") {
                let _ = main_win.eval(
                    "window.__scriptMapApp && window.__scriptMapApp.runMenuCommand && window.__scriptMapApp.runMenuCommand('selectAll');",
                );
            }
            return;
        }
        _ => {}
    }

    if let Some(main_win) = app.get_webview_window("main") {
        if should_focus_main_window(id) {
            let _ = main_win.show();
            let _ = main_win.unminimize();
            let _ = main_win.set_focus();
        }
        if let Ok(lit) = serde_json::to_string(id) {
            let js = format!(
                "window.__scriptMapApp && window.__scriptMapApp.runCommand({});",
                lit
            );
            let _ = main_win.eval(&js);
        }
    }
}

/// Tauri GUI アプリ起動（通常モード / --screenshot 隔離モード共用）
pub fn run_tauri_app(screenshot_output: Option<String>) {
    let storage = StorageBridge::new();
    let is_screenshot = screenshot_output.is_some();
    let mut isolated_cleanup_dir: Option<PathBuf> = None;

    if is_screenshot {
        let tmp_dir = crate::storage::resolve_safe_temp_dir().join(format!(
            "scriptmap-screenshot-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp_dir);
        if let Err(e) = storage.configure_isolated_test_root(&tmp_dir) {
            eprintln!("[SCREENSHOT ERROR] 隔離ストレージ初期化失敗: {}", e);
            std::process::exit(1);
        }
        isolated_cleanup_dir = Some(tmp_dir);
    }

    let app_state = Arc::new(AppState::new(storage, is_screenshot));
    let app_state_setup = Arc::clone(&app_state);
    let screenshot_out_clone = screenshot_output.clone();

    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(app_state)
        .invoke_handler(tauri::generate_handler![
            scriptmap_invoke,
            detect_ai_engines,
            fetch_url_contents,
            check_url_safety,
            screenshot_report_result
        ])
        .setup(move |app| {
            let handle = app.handle().clone();

            // ネイティブメニューバー構築
            let menu = build_app_menu(&handle, &app_state_setup.menu_registry, false)?;
            app.set_menu(menu)?;
            app.on_menu_event(|app_handle, event| {
                handle_menu_event(app_handle, event.id().as_ref());
            });

            // メインウインドウ生成
            let init_script = format!(
                r#"
                window.__isNativeMacApp = true;
                window.__isNativeApp = true;
                window.__scriptMapPlatform = {plat:?};
                window.__scriptMapJsErrors = [];
                window.addEventListener('error', function(e) {{
                  window.__scriptMapJsErrors.push('error: ' + (e.message || String(e)));
                }});
                window.addEventListener('unhandledrejection', function(e) {{
                  window.__scriptMapJsErrors.push('rejection: ' + (e.reason ? (e.reason.message || String(e.reason)) : 'unknown'));
                }});
                (function() {{
                  var origErr = console.error;
                  console.error = function() {{
                    window.__scriptMapJsErrors.push('console.error: ' + Array.from(arguments).join(' '));
                    if (origErr) origErr.apply(console, arguments);
                  }};
                }})();
                "#,
                plat = current_platform()
            );

            let theme_mode = app_state_setup.prefs.get().general.theme_mode;
            let initial_theme = if is_screenshot {
                Some(Theme::Light)
            } else {
                match theme_mode.as_str() {
                    "light" => Some(Theme::Light),
                    "dark" => Some(Theme::Dark),
                    _ => None,
                }
            };

            let mut win_builder = WebviewWindowBuilder::new(
                app,
                "main",
                WebviewUrl::App("index.html".into()),
            )
            .title("ScriptMap")
            .inner_size(1440.0, 900.0)
            .min_inner_size(1024.0, 680.0)
            .center()
            .theme(initial_theme)
            .initialization_script(&init_script);

            #[cfg(target_os = "macos")]
            {
                win_builder = win_builder
                    .title_bar_style(tauri::TitleBarStyle::Overlay)
                    .hidden_title(true);
            }

            let main_win = win_builder.build()?;

            // 起動時点で保存済み prefs.general.theme_mode をウィンドウ外観へ確実に適用
            if !is_screenshot {
                apply_window_theme(&handle, &theme_mode);
            }

            // メインウインドウが閉じられたら補助ウインドウも閉じて安全終了
            let app_for_close = handle.clone();
            main_win.on_window_event(move |ev| {
                if let tauri::WindowEvent::CloseRequested { .. } = ev {
                    if let Some(st) = app_for_close.try_state::<Arc<AppState>>() {
                        st.whisper.stop_mic_test();
                        let _ = st.prefs.flush_save();
                    }
                    if let Some(p) = app_for_close.get_webview_window("prompter") {
                        let _ = p.close();
                    }
                    if let Some(s) = app_for_close.get_webview_window("settings") {
                        let _ = s.close();
                    }
                }
            });

            // --screenshot モードの場合は非同期で全自動回帰テスト＆スクリーンショット撮影を起動
            if let Some(out_dir) = screenshot_out_clone {
                let runner_app = handle.clone();
                let runner_state = Arc::clone(&app_state_setup);
                let cleanup_dir = isolated_cleanup_dir.clone();
                tauri::async_runtime::spawn(async move {
                    let code = screenshot_runner::run_screenshot_suite(
                        runner_app.clone(),
                        runner_state,
                        out_dir,
                    )
                    .await;
                    if let Some(dir) = cleanup_dir {
                        let _ = std::fs::remove_dir_all(&dir);
                    }
                    std::process::exit(code);
                });
            }

            Ok(())
        });

    if let Err(e) = builder.run(tauri::generate_context!()) {
        eprintln!("ScriptMap 起動エラー: {}", e);
        std::process::exit(1);
    }
}
