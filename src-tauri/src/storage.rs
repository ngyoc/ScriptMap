// ローカル JSON 永続化・リビジョン順序保証・日次バックアップ・破損原本保護 (CQ01)・テスト隔離 (CQ12)

use chrono::Local;
use serde_json::Value;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

/// プロジェクト読み込み結果（欠損・正常・破損・I/Oエラーを明確に区別）
#[derive(Debug, Clone)]
pub enum StoreLoadResult {
    Missing,
    Valid(String),
    Invalid(String),
    IoError(String),
}

struct WriterState {
    latest_revision: i64,
}

#[derive(Clone)]
pub struct StorageBridge {
    inner: Arc<StorageInner>,
}

struct StorageInner {
    data_dir: RwLock<PathBuf>,
    is_isolated_for_test: RwLock<bool>,
    recovery_locked: RwLock<bool>,
    writer: Mutex<WriterState>,
}

impl StorageBridge {
    /// デフォルトの OS 標準データディレクトリ（環境変数 SCRIPTMAP_DATA_DIR を優先）
    pub fn new() -> Self {
        let (dir, isolated) = if let Ok(env_dir) = std::env::var("SCRIPTMAP_DATA_DIR") {
            let trimmed = env_dir.trim();
            if !trimmed.is_empty() {
                let p = PathBuf::from(trimmed);
                let is_iso = Self::normalize_path(&p) != Self::normalize_path(&Self::default_prod_dir());
                (p, is_iso)
            } else {
                (Self::default_prod_dir(), false)
            }
        } else {
            (Self::default_prod_dir(), false)
        };

        Self {
            inner: Arc::new(StorageInner {
                data_dir: RwLock::new(dir),
                is_isolated_for_test: RwLock::new(isolated),
                recovery_locked: RwLock::new(false),
                writer: Mutex::new(WriterState {
                    latest_revision: -1,
                }),
            }),
        }
    }

    /// OS 標準の本番データフォルダ（macOS: ~/Library/Application Support/ScriptMap / Windows: %APPDATA%\ScriptMap）
    pub fn default_prod_dir() -> PathBuf {
        dirs::data_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("ScriptMap")
    }

    fn normalize_path(p: &Path) -> PathBuf {
        fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
    }

    pub fn data_dir(&self) -> PathBuf {
        self.inner.data_dir.read().unwrap().clone()
    }

    pub fn projects_file(&self) -> PathBuf {
        self.data_dir().join("projects.json")
    }

    pub fn prefs_file(&self) -> PathBuf {
        self.data_dir().join("prefs.json")
    }

    pub fn backups_dir(&self) -> PathBuf {
        self.data_dir().join("backups")
    }

    /// Whisper モデル格納ディレクトリ（隔離テストモード時は本番 AppSupport 配下へ絶対に書き込まない: CQ12）
    pub fn models_dir(&self) -> PathBuf {
        if self.is_isolated_for_test() {
            return self.data_dir().join("models");
        }
        Self::default_prod_dir().join("models")
    }

    pub fn is_isolated_for_test(&self) -> bool {
        *self.inner.is_isolated_for_test.read().unwrap()
    }

    pub fn is_recovery_locked(&self) -> bool {
        *self.inner.recovery_locked.read().unwrap()
    }

    pub fn set_recovery_locked(&self, locked: bool) {
        *self.inner.recovery_locked.write().unwrap() = locked;
    }

    /// --selftest / --screenshot 実行時に保存先を隔離一時ディレクトリへ切り替える（本番データ完全保護）
    pub fn configure_isolated_test_root(&self, dir: &Path) -> Result<(), String> {
        let prod = Self::normalize_path(&Self::default_prod_dir());
        fs::create_dir_all(dir)
            .map_err(|e| format!("隔離ディレクトリの作成に失敗しました: {}", e))?;
        let target = Self::normalize_path(dir);
        if target == prod {
            return Err("テストモードで本番ディレクトリを指定することはできません".to_string());
        }
        *self.inner.data_dir.write().unwrap() = target;
        *self.inner.is_isolated_for_test.write().unwrap() = true;
        *self.inner.recovery_locked.write().unwrap() = false;
        self.reset_writer_revision();
        Ok(())
    }

    pub fn reset_writer_revision(&self) {
        let mut w = self.inner.writer.lock().unwrap();
        w.latest_revision = -1;
    }

    /// プロジェクト JSON を読み込み、構文＋最低限スキーマを検証して状態別に返す（CQ01）
    pub fn load_projects_result(&self) -> StoreLoadResult {
        let path = self.projects_file();
        if !path.exists() {
            self.set_recovery_locked(false);
            return StoreLoadResult::Missing;
        }
        match fs::read_to_string(&path) {
            Ok(text) => {
                let parsed: Value = match serde_json::from_str(&text) {
                    Ok(v) => v,
                    Err(_) => {
                        self.set_recovery_locked(true);
                        return StoreLoadResult::Invalid(
                            "projects.json の形式が破損しています".to_string(),
                        );
                    }
                };
                let valid_projects = parsed
                    .get("projects")
                    .and_then(|v| v.as_array())
                    .map(|arr| !arr.is_empty() && arr.iter().all(|item| item.is_object()))
                    .unwrap_or(false);
                if !valid_projects {
                    self.set_recovery_locked(true);
                    return StoreLoadResult::Invalid(
                        "projects.json に有効なプロジェクトが含まれていません".to_string(),
                    );
                }
                self.set_recovery_locked(false);
                StoreLoadResult::Valid(text)
            }
            Err(e) => {
                self.set_recovery_locked(true);
                StoreLoadResult::IoError(e.to_string())
            }
        }
    }

    /// 読み込み成功時のみ文字列を返すヘルパー
    pub fn load_projects_json(&self) -> Option<String> {
        match self.load_projects_result() {
            StoreLoadResult::Valid(s) => Some(s),
            _ => None,
        }
    }

    /// シリアル排他ロック・リビジョン順序保証・アトミック書込・日次バックアップ付きで保存（CQ01 保護あり）
    pub fn save_projects_json(
        &self,
        json: &str,
        revision: Option<i64>,
        enable_daily_backup: bool,
    ) -> Result<bool, String> {
        if self.is_recovery_locked() {
            return Err("破損ファイルを保護中のため自動上書きを拒否しました".to_string());
        }

        let mut writer = self.inner.writer.lock().unwrap();
        if let Some(rev) = revision {
            if rev < writer.latest_revision {
                // 古いリビジョンの遅延書き込みを無視し、新しい状態を巻き戻さない
                return Ok(false);
            }
        }

        // 保存前の JSON 妥当性チェック
        serde_json::from_str::<Value>(json)
            .map_err(|e| format!("保存するJSONが不正です: {}", e))?;

        let dir = self.data_dir();
        let file = self.projects_file();
        let bdir = self.backups_dir();

        fs::create_dir_all(&dir)
            .map_err(|e| format!("データディレクトリの作成に失敗しました: {}", e))?;

        // 日次バックアップ（既存有効ファイルがあり、今日分が未作成なら複製）
        if enable_daily_backup && file.exists() {
            let today = Local::now().format("%Y-%m-%d").to_string();
            let backup_file = bdir.join(format!("projects-{}.json", today));
            if !backup_file.exists() {
                if fs::create_dir_all(&bdir).is_ok() {
                    if let Ok(prev) = fs::read(&file) {
                        if serde_json::from_slice::<Value>(&prev).is_ok() {
                            let _ = atomic_write(&backup_file, &prev);
                        }
                    }
                }
            }
        }

        atomic_write(&file, json.as_bytes())
            .map_err(|e| format!("projects.json の保存に失敗しました: {}", e))?;

        if let Some(rev) = revision {
            writer.latest_revision = rev;
        }
        Ok(true)
    }
}

/// 一時ファイルへ書き込んで sync → rename による安全なアトミック書き込み
/// （Windows で置換先が存在する場合も安全に上書きできるようフォールバック付き）
pub fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("tmp");
    let tmp_name = format!(".{}.{}.tmp", file_name, uuid::Uuid::new_v4().simple());
    let tmp_path = path.with_file_name(tmp_name);

    {
        let mut f = fs::File::create(&tmp_path)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }

    if let Err(err) = fs::rename(&tmp_path, path) {
        // Windows 等で既存ファイルへの rename が失敗した場合のフォールバック
        #[cfg(target_os = "windows")]
        {
            if path.exists() {
                let _ = fs::remove_file(path);
                if fs::rename(&tmp_path, path).is_ok() {
                    return Ok(());
                }
            }
        }
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    Ok(())
}

/// 指定ディレクトリが実在し書き込み可能な絶対パスかを検証する
fn is_usable_existing_dir(path: &Path) -> bool {
    if path.as_os_str().is_empty() || !path.is_absolute() || !path.is_dir() {
        return false;
    }
    fs::metadata(path)
        .map(|m| m.is_dir() && !m.permissions().readonly())
        .unwrap_or(false)
}

/// 候補パス（通常は `std::env::temp_dir()`）を検証し、存在しない場合は再作成せず
/// OS 標準の恒久一時ディレクトリへフォールバックして実在ディレクトリを保証する
pub fn resolve_safe_temp_dir_from(preferred: Option<&Path>) -> PathBuf {
    if let Some(dir) = preferred {
        if is_usable_existing_dir(dir) {
            return dir.to_path_buf();
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        let system_tmp = Path::new("/tmp");
        if is_usable_existing_dir(system_tmp) {
            return system_tmp.to_path_buf();
        }

        if let Some(base) = dirs::cache_dir().or_else(dirs::data_local_dir) {
            let app_tmp = base.join("ScriptMap").join("tmp");
            if fs::create_dir_all(&app_tmp).is_ok() && app_tmp.is_dir() {
                return app_tmp;
            }
        }

        let var_tmp = Path::new("/var/tmp");
        if is_usable_existing_dir(var_tmp) {
            return var_tmp.to_path_buf();
        }
    }

    #[cfg(target_os = "windows")]
    {
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA") {
            if !local_app_data.is_empty() {
                candidates.push(PathBuf::from(local_app_data).join("Temp"));
            }
        }
        if let Some(user_profile) = std::env::var_os("USERPROFILE") {
            if !user_profile.is_empty() {
                candidates.push(
                    PathBuf::from(user_profile)
                        .join("AppData")
                        .join("Local")
                        .join("Temp"),
                );
            }
        }
        candidates.push(PathBuf::from(r"C:\Windows\Temp"));
        if let Some(base) = dirs::cache_dir().or_else(dirs::data_local_dir) {
            candidates.push(base.join("ScriptMap").join("tmp"));
        }

        for cand in candidates {
            if is_usable_existing_dir(&cand) {
                return cand;
            }
            if fs::create_dir_all(&cand).is_ok() && cand.is_dir() {
                return cand;
            }
        }
    }

    // 最終フォールバック（通常は上の候補で必ず実在ディレクトリが返る）
    let fallback = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let _ = fs::create_dir_all(&fallback);
    fallback
}

/// 実在・書込保証付きの一時ディレクトリを毎回動的に解決する
pub fn resolve_safe_temp_dir() -> PathBuf {
    let current = std::env::temp_dir();
    resolve_safe_temp_dir_from(Some(&current))
}

/// アプリ起動時（シングルスレッドの `main()` 冒頭）に消滅済み TMPDIR / TEMP / TMP を実在パスへ補正する
pub fn sanitize_process_temp_env() -> PathBuf {
    let safe_dir = resolve_safe_temp_dir();

    #[cfg(not(target_os = "windows"))]
    {
        if let Some(val) = std::env::var_os("TMPDIR") {
            let p = PathBuf::from(&val);
            if !is_usable_existing_dir(&p) {
                std::env::set_var("TMPDIR", &safe_dir);
            }
        }
    }

    #[cfg(target_os = "windows")]
    {
        for key in ["TEMP", "TMP"] {
            if let Some(val) = std::env::var_os(key) {
                let p = PathBuf::from(&val);
                if !is_usable_existing_dir(&p) {
                    std::env::set_var(key, &safe_dir);
                }
            }
        }
    }

    safe_dir
}

/// 同梱 sample-script.xmind バイト列
pub const SAMPLE_XMIND_BYTES: &[u8] = include_bytes!("../../WebUI/sample-script.xmind");
