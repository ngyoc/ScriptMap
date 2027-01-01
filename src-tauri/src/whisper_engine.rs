// オンデバイス whisper.cpp (whisper-rs) 音声認識エンジン・モデル管理・メモリ即時解放

use crate::audio::{
    probe_audio_duration_sec, stream_decode_audio_file_chunks, AudioCaptureHandle, AudioChunk,
    AudioLevelFrame, ChannelGate,
};
use crate::diarizer::{extract_zoom_speaker_name, OnlineSpeakerDiarizer, SpeakerProfile};
use crate::storage::StorageBridge;
use crate::system_audio::{SystemAudioCaptureHandle, SystemAudioOptions};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Instant;
use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

/// 利用可能な GGML Whisper モデルカタログ定義
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WhisperModelSpec {
    pub filename: String,
    pub display_name: String,
    pub description: String,
    pub size_bytes: u64,
    pub size_label: String,
    pub download_url: String,
    pub recommended: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WhisperModelStatus {
    pub filename: String,
    pub display_name: String,
    pub description: String,
    pub size_bytes: u64,
    pub size_label: String,
    pub installed: bool,
    pub actual_size_bytes: Option<u64>,
    pub actual_size_label: Option<String>,
    pub recommended: bool,
    pub path: Option<String>,
}

#[derive(Debug, Clone)]
pub struct RecordingOptions {
    pub device_uid: Option<String>,
    pub threshold: f32,
    pub silence_sec: f64,
    pub max_chunk_sec: f64,
    pub unload_model_on_stop: bool,
    pub model_filename: String,
    pub project_id: Option<String>,
    pub session_id: String,
    /// "mic"（マイクだけ） | "meeting"（通話相手も：自分のマイク＋相手の音）
    pub recording_mode: String,
    /// 自分チャンネルの話者名（既定「自分」）
    pub self_speaker_name: String,
    /// 相手音声／単一マイクでの声紋クラスタリング話者分離 ON/OFF
    pub diarize_speakers: bool,
    /// 声紋クラスタリング感度: "high" | "standard" | "low"
    pub diarize_sensitivity: String,
    /// 案件に記憶済みの声紋プロファイル一覧
    pub speaker_profiles: Vec<SpeakerProfile>,
    /// 案件タイトル・マップ見出し等から生成した Whisper initial_prompt ヒント
    pub context_prompt: Option<String>,
    /// 録音開始時のミュート状態（録音中のつなぎ直しで引き継ぐ）
    pub mic_muted: bool,
    pub system_muted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WhisperStateEvent {
    pub state: String, // "loading" | "downloading" | "recording" | "warning" | "systemAudio" | "stopped" | "error"
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub progress: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub needs_system_audio_permission: Option<bool>,
    /// 相手側の取り込みの実際の状態: "off" | "connecting" | "waiting" | "active" | "failed"
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system_audio: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptEvent {
    pub text: String,
    pub speaker: String,
    pub speaker_id: String,
    pub channel: String, // "mic" | "system" | "file"
    pub chunk_start_sec: f64,
    pub chunk_end_sec: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speaker_profile: Option<SpeakerProfile>,
}

/// Zoom 個別録音フォルダ統合文字起こしの1セグメント
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ZoomMergedSegment {
    pub text: String,
    pub speaker: String,
    pub speaker_id: String,
    pub source_file: String,
    pub chunk_start_sec: f64,
    pub chunk_end_sec: f64,
}

pub fn model_catalog() -> Vec<WhisperModelSpec> {
    vec![
        WhisperModelSpec {
            filename: "ggml-base-q5_1.bin".to_string(),
            display_name: "Base Q5（超軽量）".to_string(),
            description: "最速起動・省メモリ。動作テストや簡易メモ向け。".to_string(),
            size_bytes: 59_700_000,
            size_label: "57 MB".to_string(),
            download_url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base-q5_1.bin".to_string(),
            recommended: false,
        },
        WhisperModelSpec {
            filename: "ggml-small-q5_1.bin".to_string(),
            display_name: "Small Q5（軽量）".to_string(),
            description: "省メモリ環境向けの軽量モデル。".to_string(),
            size_bytes: 199_200_000,
            size_label: "190 MB".to_string(),
            download_url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small-q5_1.bin".to_string(),
            recommended: false,
        },
        WhisperModelSpec {
            filename: "ggml-medium-q5_0.bin".to_string(),
            display_name: "Medium Q5（中精度）".to_string(),
            description: "標準的な日本語会話向けの中精度モデル。".to_string(),
            size_bytes: 539_000_000,
            size_label: "514 MB".to_string(),
            download_url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-medium-q5_0.bin".to_string(),
            recommended: false,
        },
        WhisperModelSpec {
            filename: "ggml-large-v3-turbo-q5_0.bin".to_string(),
            display_name: "Large v3 Turbo Q5（高精度・推奨）".to_string(),
            description: "Apple Silicon Metal GPU で高速動作し、日本語・固有名詞の精度が大幅に高い主力モデル。".to_string(),
            size_bytes: 601_900_000,
            size_label: "574 MB".to_string(),
            download_url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo-q5_0.bin".to_string(),
            recommended: true,
        },
        WhisperModelSpec {
            filename: "ggml-large-v3-turbo.bin".to_string(),
            display_name: "Large v3 Turbo（最高精度）".to_string(),
            description: "量子化なしの最高精度モデル（メモリ余裕のある環境向け）。".to_string(),
            size_bytes: 1_653_562_409,
            size_label: "1.54 GB".to_string(),
            download_url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo.bin".to_string(),
            recommended: false,
        },
    ]
}

/// 推奨モデル（recommended: true）のファイル名を返す
pub fn recommended_model_filename() -> String {
    model_catalog()
        .into_iter()
        .find(|m| m.recommended)
        .map(|m| m.filename)
        .unwrap_or_else(|| "ggml-large-v3-turbo-q5_0.bin".to_string())
}

pub fn format_bytes_abs(bytes: u64) -> String {
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    if (bytes as f64) >= GB {
        format!("{:.2} GB", bytes as f64 / GB)
    } else {
        format!("{} MB", ((bytes as f64) / MB).round() as u64)
    }
}

/// 既知のモデルファイルを解決（隔離テスト時の安全規則 CQ12 を厳守）
pub fn resolve_installed_model_path(
    storage: &StorageBridge,
    preferred_filename: &str,
) -> Option<(PathBuf, String)> {
    let models_dir = storage.models_dir();
    let preferred = models_dir.join(preferred_filename);
    if is_valid_model_file(&preferred) {
        return Some((preferred, preferred_filename.to_string()));
    }
    // 選択済みが無い場合、推奨モデルを最優先し、それ以外のインストール済みモデルを探索
    let catalog = model_catalog();
    if let Some(rec) = catalog.iter().find(|m| m.recommended) {
        let cand = models_dir.join(&rec.filename);
        if is_valid_model_file(&cand) {
            return Some((cand, rec.filename.clone()));
        }
    }
    for spec in catalog.iter().rev() {
        let cand = models_dir.join(&spec.filename);
        if is_valid_model_file(&cand) {
            return Some((cand, spec.filename.clone()));
        }
    }
    // 環境変数で明示指定された読み取り専用モデルパス（オフライン/CI検証用）
    if let Ok(env_model) = std::env::var("SCRIPTMAP_WHISPER_MODEL") {
        let p = PathBuf::from(env_model.trim());
        if is_valid_model_file(&p) {
            let name = p
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("custom-whisper.bin")
                .to_string();
            return Some((p, name));
        }
    }
    None
}

fn is_valid_model_file(path: &Path) -> bool {
    fs::metadata(path)
        .map(|m| m.is_file() && m.len() >= 1_000_000) // 1MB以上（破損・空ファイル除外）
        .unwrap_or(false)
}

pub fn list_models_status(storage: &StorageBridge) -> Vec<WhisperModelStatus> {
    let models_dir = storage.models_dir();
    model_catalog()
        .into_iter()
        .map(|spec| {
            let path = models_dir.join(&spec.filename);
            let meta = fs::metadata(&path).ok();
            let installed = meta
                .as_ref()
                .map(|m| m.is_file() && m.len() >= 1_000_000)
                .unwrap_or(false);
            let actual_bytes = if installed {
                meta.map(|m| m.len())
            } else {
                None
            };
            WhisperModelStatus {
                filename: spec.filename,
                display_name: spec.display_name,
                description: spec.description,
                size_bytes: spec.size_bytes,
                size_label: spec.size_label,
                installed,
                actual_size_bytes: actual_bytes,
                actual_size_label: actual_bytes.map(format_bytes_abs),
                recommended: spec.recommended,
                path: if installed {
                    Some(path.to_string_lossy().to_string())
                } else {
                    None
                },
            }
        })
        .collect()
}

pub fn cached_model_summary(storage: &StorageBridge, preferred: &str) -> String {
    if let Some((_, name)) = resolve_installed_model_path(storage, preferred) {
        return format!("{}（オンデバイス whisper.cpp）", name);
    }
    "未取得（設定 ＞ 文字起こし からダウンロード可能）".to_string()
}

/// モデルを削除して空き容量を回復する
pub fn delete_model_file(storage: &StorageBridge, filename: &str) -> Result<u64, String> {
    if filename.contains('/') || filename.contains('\\') || filename.contains("..") {
        return Err("不正なモデルファイル名です".to_string());
    }
    let path = storage.models_dir().join(filename);
    if !path.exists() {
        return Ok(0);
    }
    let freed = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    fs::remove_file(&path).map_err(|e| format!("モデルの削除に失敗しました: {}", e))?;
    Ok(freed)
}

/// 指定モデルを HuggingFace からダウンロード（進捗コールバック＋一時ファイルからの原子的リネーム）
pub async fn download_model_with_progress<F>(
    storage: &StorageBridge,
    filename: &str,
    on_progress: F,
) -> Result<PathBuf, String>
where
    F: Fn(f64, u64, u64) + Send + Sync + 'static,
{
    let spec = model_catalog()
        .into_iter()
        .find(|m| m.filename == filename)
        .ok_or_else(|| format!("不明なモデル名です: {}", filename))?;

    let models_dir = storage.models_dir();
    fs::create_dir_all(&models_dir)
        .map_err(|e| format!("モデル保存先ディレクトリの作成に失敗しました: {}", e))?;

    let dest = models_dir.join(&spec.filename);
    if is_valid_model_file(&dest) {
        let len = fs::metadata(&dest).map(|m| m.len()).unwrap_or(spec.size_bytes);
        on_progress(1.0, len, len);
        return Ok(dest);
    }

    let part_path = models_dir.join(format!("{}.part", spec.filename));
    let client = reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(20))
        .build()
        .map_err(|e| format!("HTTPクライアント初期化失敗: {}", e))?;

    let resp = client
        .get(&spec.download_url)
        .send()
        .await
        .map_err(|e| format!("モデルダウンロード接続失敗: {}", e))?;

    if !resp.status().is_success() {
        return Err(format!("モデルダウンロード HTTP エラー: {}", resp.status()));
    }

    let total = resp.content_length().unwrap_or(spec.size_bytes);
    let mut file = fs::File::create(&part_path)
        .map_err(|e| format!("一時ファイル作成失敗: {}", e))?;

    let mut downloaded: u64 = 0;
    let mut last_reported_pct: i32 = -1;
    let mut stream = resp.bytes_stream();

    while let Some(chunk_res) = stream.next().await {
        let chunk = match chunk_res {
            Ok(c) => c,
            Err(e) => {
                let _ = fs::remove_file(&part_path);
                return Err(format!("ダウンロード通信エラー: {}", e));
            }
        };
        if let Err(e) = file.write_all(&chunk) {
            let _ = fs::remove_file(&part_path);
            return Err(format!("ファイル書き込みエラー: {}", e));
        }
        downloaded += chunk.len() as u64;
        let frac = if total > 0 {
            (downloaded as f64 / total as f64).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let pct = (frac * 100.0).floor() as i32;
        if pct != last_reported_pct {
            last_reported_pct = pct;
            on_progress(frac, downloaded, total);
        }
    }

    let _ = file.sync_all();
    drop(file);

    if let Err(e) = fs::rename(&part_path, &dest) {
        let _ = fs::remove_file(&part_path);
        return Err(format!("モデルファイルの配置に失敗しました: {}", e));
    }

    on_progress(1.0, downloaded, total.max(downloaded));
    Ok(dest)
}

/// whisper-rs で 1 チャンクの 16kHz モノラル PCM を日本語文字起こしする
fn infer_chunk_ja(
    ctx: &WhisperContext,
    samples: &[f32],
    context_prompt: Option<&str>,
) -> Result<String, String> {
    if samples.len() < 3200 {
        // 0.2秒未満はスキップ
        return Ok(String::new());
    }

    // 音響エネルギーゲート：極端な低エネルギー・環境ノイズのみチャンクを推論前に除外
    let (chunk_rms, chunk_peak) = compute_chunk_energy(samples);
    if chunk_peak < 0.004 || chunk_rms < 0.0012 {
        return Ok(String::new());
    }

    let mut state = ctx
        .create_state()
        .map_err(|e| format!("Whisper 推論ステート作成失敗: {}", e))?;

    let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 5 });
    let threads = std::thread::available_parallelism()
        .map(|n| n.get().clamp(2, 6) as i32)
        .unwrap_or(4);
    params.set_n_threads(threads);
    params.set_language(Some("ja"));
    params.set_translate(false);
    params.set_print_special(false);
    params.set_print_progress(false);
    params.set_print_realtime(false);
    params.set_print_timestamps(false);
    params.set_suppress_blank(true);
    params.set_suppress_nst(true);
    params.set_no_context(true);
    params.set_single_segment(false);
    params.set_no_speech_thold(0.6);
    params.set_logprob_thold(-1.0);
    params.set_entropy_thold(2.4);

    // 案件コンテキスト（台本・マップ固有名詞ヒント）を initial_prompt として注入
    let sanitized_prompt = sanitize_context_prompt(context_prompt);
    if let Some(ref p) = sanitized_prompt {
        params.set_initial_prompt(p);
    }

    state
        .full(params, samples)
        .map_err(|e| format!("Whisper 推論エラー: {}", e))?;

    let num_segments = state.full_n_segments();
    // ヒントの語を1つだけ、はっきり話したと見なせるときは「ヒントの写し」として捨てない（社名だけの返事など）
    let spoken_term = sanitized_prompt.as_deref().is_some_and(|p| {
        let mut full = String::new();
        let mut max_no_speech = 0.0f32;
        for i in 0..num_segments {
            if let Some(seg) = state.get_segment(i) {
                max_no_speech = max_no_speech.max(seg.no_speech_probability());
                full.push_str(&seg.to_str_lossy().unwrap_or_default());
            }
        }
        max_no_speech < 0.3 && chunk_rms >= 0.012 && is_single_prompt_term(&full, p)
    });
    let sanitized_prompt = if spoken_term { None } else { sanitized_prompt };
    let mut out = String::new();
    for i in 0..num_segments {
        if let Some(seg) = state.get_segment(i) {
            // 無音確率が高いセグメントは無音誤爆として除外
            if seg.no_speech_probability() >= 0.75 {
                continue;
            }
            if let Ok(text) = seg.to_str_lossy() {
                let trimmed = text.trim();
                if let Some(valid) = filter_whisper_hallucination(trimmed, sanitized_prompt.as_deref()) {
                    // 日本語どうしの間には空白を入れない（1つの文の途中に空白が残るため）
                    let ascii_edge = out.chars().last().is_some_and(|c| c.is_ascii_alphanumeric())
                        && valid.chars().next().is_some_and(|c| c.is_ascii_alphanumeric());
                    if ascii_edge {
                        out.push(' ');
                    }
                    out.push_str(&valid);
                }
            }
        }
    }
    let final_out = out.trim();
    if final_out.is_empty() {
        return Ok(String::new());
    }
    match filter_whisper_hallucination(final_out, sanitized_prompt.as_deref()) {
        Some(cleaned) => Ok(cleaned),
        None => Ok(String::new()),
    }
}

fn compute_chunk_energy(samples: &[f32]) -> (f32, f32) {
    if samples.is_empty() {
        return (0.0, 0.0);
    }
    let mut sum_sq = 0.0f64;
    let mut peak = 0.0f32;
    for &x in samples {
        let v = if x.is_finite() { x } else { 0.0 };
        sum_sq += (v as f64) * (v as f64);
        let a = v.abs();
        if a > peak {
            peak = a;
        }
    }
    ((sum_sq / samples.len() as f64).sqrt() as f32, peak)
}

fn sanitize_context_prompt(prompt: Option<&str>) -> Option<String> {
    let raw = prompt?.trim();
    if raw.is_empty() {
        return None;
    }
    let cleaned: String = raw
        .chars()
        .filter(|c| !c.is_control())
        .take(240)
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// 比較用の正規化（句読点・空白・括弧・記号類を除去し ASCII 小文字化）
fn normalize_for_hallucination_check(text: &str) -> String {
    text.chars()
        .filter(|&c| {
            !c.is_whitespace()
                && !matches!(
                    c,
                    '。' | '、' | '，' | '．' | '.' | ',' | '!' | '！' | '?' | '？' | '…' | '・'
                        | 'ー' | '―' | '—' | '-' | '_' | '~' | '〜' | '\u{266A}' | '\u{266B}' | '\u{266C}' | '\u{2669}'
                        | '[' | ']' | '(' | ')' | '（' | '）' | '【' | '】' | '「' | '」' | '『' | '』'
                        | ':' | '：' | ';' | '；' | '"' | '\'' | '*' | '/' | '／' | '|' | '｜'
                )
        })
        .flat_map(|c| c.to_lowercase())
        .collect()
}

fn is_japanese_char(c: char) -> bool {
    matches!(
        c as u32,
        0x3040..=0x309F // ひらがな
            | 0x30A0..=0x30FF // カタカナ
            | 0x31F0..=0x31FF // カタカナ拡張
            | 0x4E00..=0x9FFF // CJK 統合漢字
            | 0x3400..=0x4DBF // CJK 拡張 A
            | 0xFF66..=0xFF9F // 半角カタカナ
    )
}

fn is_foreign_non_target_script(c: char) -> bool {
    matches!(
        c as u32,
        0xAC00..=0xD7AF // ハングル音節
            | 0x1100..=0x11FF // ハングル字母
            | 0x3130..=0x318F // ハングル互換字母
            | 0x0400..=0x052F // キリル文字
            | 0x0600..=0x06FF // アラビア文字
            | 0x0750..=0x077F // アラビア補助
            | 0x0E00..=0x0E7F // タイ文字
            | 0x0900..=0x097F // デーヴァナーガリー
            | 0x0590..=0x05FF // ヘブライ文字
            | 0x0370..=0x03FF // ギリシャ文字
    )
}

/// 同一文字が5回以上連続して文字列の大半を占めるノイズを検出
fn has_excessive_char_run(text: &str) -> bool {
    let chars: Vec<char> = text
        .chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '、' | '。' | ',' | '.'))
        .collect();
    if chars.len() < 5 {
        return false;
    }
    let mut max_run = 1usize;
    let mut cur_run = 1usize;
    for i in 1..chars.len() {
        if chars[i] == chars[i - 1] {
            cur_run += 1;
            if cur_run > max_run {
                max_run = cur_run;
            }
        } else {
            cur_run = 1;
        }
    }
    // 同じ1文字が5回以上連続し、かつ全体の半分以上を占める／あるいは8回以上の暴走連続
    (max_run >= 5 && max_run * 2 >= chars.len()) || max_run >= 8
}

/// 同一短フレーズ（2〜12文字）が3回以上連続反復する Whisper ループ暴走を検出
fn has_phrase_loop_hallucination(text: &str) -> bool {
    // 句読点・空白を除去した文字列で連続反復を検出（例：「です。です。です。」「はい、はい、はい、はい」）
    let norm: Vec<char> = text
        .chars()
        .filter(|c| {
            !c.is_whitespace()
                && !matches!(c, '。' | '、' | '，' | '．' | '.' | ',' | '!' | '！' | '?' | '？' | '…' | '・')
        })
        .collect();
    let n = norm.len();
    if n < 6 {
        return false;
    }
    let max_unit = (n / 3).min(12);
    for unit_len in 2..=max_unit {
        for start in 0..=(n - unit_len * 3) {
            let pat = &norm[start..start + unit_len];
            let mut reps = 1usize;
            while start + (reps + 1) * unit_len <= n
                && &norm[start + reps * unit_len..start + (reps + 1) * unit_len] == pat
            {
                reps += 1;
            }
            if reps >= 3 {
                let covered = reps * unit_len;
                // ループ部分が全体の60%以上、または4回以上反復していればループ暴走とみなす
                if covered * 10 >= n * 6 || reps >= 4 {
                    return true;
                }
            }
        }
    }
    false
}

/// 出力が、ヒントに並べた語のちょうど1つと同じか
pub fn is_single_prompt_term(text: &str, context_prompt: &str) -> bool {
    let norm = normalize_for_hallucination_check(text);
    !norm.is_empty()
        && context_prompt
            .split(|c: char| matches!(c, '、' | ',' | '，' | '\n'))
            .any(|k| normalize_for_hallucination_check(k) == norm)
}

/// initial_prompt のキーワード列をそのままオウム返しした異常出力かを判定
fn is_context_prompt_echo(text: &str, context_prompt: &str) -> bool {
    let norm_out = normalize_for_hallucination_check(text);
    let norm_prompt = normalize_for_hallucination_check(context_prompt);
    if norm_out.chars().count() < 4 || norm_prompt.chars().count() < 4 {
        return false;
    }
    // 出力全体がそのまま initial_prompt の連続部分文字列に完全一致する場合（丸写し）
    if norm_prompt.contains(&norm_out) {
        return true;
    }
    // 読点区切りのプロンプトキーワードを2個以上そのまま並べただけの場合も除外
    let keywords: Vec<String> = context_prompt
        .split(|c: char| matches!(c, '、' | ',' | '，' | '・' | '\n' | '/'))
        .map(normalize_for_hallucination_check)
        .filter(|k| k.chars().count() >= 2)
        .collect();
    if keywords.len() >= 2 {
        let mut remainder = norm_out.clone();
        let mut matched_kw = 0usize;
        for kw in &keywords {
            if remainder.contains(kw.as_str()) {
                matched_kw += 1;
                remainder = remainder.replacen(kw.as_str(), "", 1);
            }
        }
        if matched_kw >= 2 && remainder.chars().count() <= 2 {
            return true;
        }
    }
    false
}

/// 括弧ト書きや無音記号のみの文字列かを判定
fn is_bracket_or_symbol_only(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return true;
    }
    let mut outside = String::new();
    let mut depth: i32 = 0;
    for c in trimmed.chars() {
        if matches!(c, '[' | '(' | '（' | '【' | '\u{266A}' | '\u{266B}' | '\u{266C}' | '\u{2669}') {
            depth += 1;
            continue;
        }
        if matches!(c, ']' | ')' | '）' | '】') {
            depth = (depth - 1).max(0);
            continue;
        }
        if depth == 0 {
            outside.push(c);
        }
    }
    normalize_for_hallucination_check(&outside).is_empty()
}

/// 多層ハルシネーション（異常出力）フィルタ：除外すべきノイズなら None、有効な発話なら Some(整形済み文字列) を返す
pub fn filter_whisper_hallucination(text: &str, context_prompt: Option<&str>) -> Option<String> {
    let t = text.trim();
    if t.is_empty() {
        return None;
    }
    // 1. 記号・句読点・括弧ト書きのみ
    if is_bracket_or_symbol_only(t) {
        return None;
    }
    let norm = normalize_for_hallucination_check(t);
    if norm.is_empty() {
        return None;
    }

    // 2. 定型幻覚フレーズ（部分一致で即除外：YouTube / 放送字幕由来の幻覚）
    let substring_blacklist = [
        "ご視聴ありがとうございました",
        "ご視聴ありがとう",
        "ご覧いただきありがとう",
        "チャンネル登録",
        "高評価",
        "ベルマーク",
        "字幕作成",
        "字幕協力",
        "字幕制作",
        "字幕提供",
        "次回もお楽しみに",
        "最後までご視聴",
        "subtitlesby",
        "amaraorg",
        "thanksforwatching",
        "thankyouforwatching",
        "pleasesubscribe",
    ];
    if substring_blacklist.iter().any(|p| norm.contains(p)) {
        return None;
    }

    // 翻訳： / 提供： などの放送クレジット定型プレフィックス
    let lower_trim = t.to_lowercase();
    if lower_trim.starts_with("翻訳:")
        || lower_trim.starts_with("翻訳：")
        || lower_trim.starts_with("提供:")
        || lower_trim.starts_with("提供：")
        || lower_trim.starts_with("字幕:")
        || lower_trim.starts_with("字幕：")
    {
        return None;
    }

    // 3. 単発無音幻覚（正規化完全一致）
    let exact_blacklist = [
        "ありがとうございました",
        "ありがとうございます",
        "おやすみなさい",
        "お疲れ様でした",
        "お疲れ様です",
        "字幕",
        "提供",
        "翻訳",
        "音楽",
        "拍手",
        "笑い",
        "無音",
        "mbc",
        "nhk",
        "tbs",
        "テレビ東京",
        "フジテレビ",
        "日本テレビ",
        "テレビ朝日",
        "music",
        "applause",
        "laughter",
        "silence",
        "thankyou",
        "bye",
        "you",
    ];
    if exact_blacklist.contains(&norm.as_str()) {
        return None;
    }

    // 4. 同一文字の異常連続（例：あああああ / んんんんん / ーーーーー / wwwww）
    if has_excessive_char_run(t) {
        return None;
    }

    // 5. 同一短フレーズの異常ループ反復（例：です。です。です。 / はい、はい、はい、はい）
    if has_phrase_loop_hallucination(t) {
        return None;
    }

    // 6. 非対象外国文字のみの誤爆除外（ハングル・キリル・アラビア・タイ等のみ）
    let jp_count = t.chars().filter(|&c| is_japanese_char(c)).count();
    let foreign_count = t.chars().filter(|&c| is_foreign_non_target_script(c)).count();
    let ascii_word_chars = t.chars().filter(|c| c.is_ascii_alphabetic()).count();
    if foreign_count > 0 && jp_count == 0 && ascii_word_chars < 2 {
        return None;
    }
    if foreign_count >= 3 && foreign_count > jp_count * 2 {
        return None;
    }

    // 7. initial_prompt の丸写しオウム返し防止
    if let Some(prompt) = context_prompt {
        if is_context_prompt_echo(t, prompt) {
            return None;
        }
    }

    Some(t.to_string())
}

/// 無音時・ノイズ時に発生する Whisper の異常出力（ハルシネーション）判定（簡易公開ラッパー）
pub fn is_whisper_hallucination(text: &str) -> bool {
    filter_whisper_hallucination(text, None).is_none()
}

fn load_whisper_context(model_path: &Path) -> Result<WhisperContext, String> {
    let mut params = WhisperContextParameters::default();
    // macOS では Metal GPU を有効化、Windows/Linux では自動（CPU AVX2）
    #[cfg(target_os = "macos")]
    {
        params.use_gpu(true);
    }
    let path_str = model_path
        .to_str()
        .ok_or_else(|| "モデルパスが UTF-8 ではありません".to_string())?;
    WhisperContext::new_with_params(path_str, params)
        .map_err(|e| format!("Whisper モデルの読み込みに失敗しました: {}", e))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AudioChannel {
    Mic,
    System,
}

struct TaggedAudioChunk {
    channel: AudioChannel,
    chunk: AudioChunk,
}

/// 相手側は録音の途中からつながることがあるので、時刻を録音開始からの経過に合わせ直す
fn align_system_chunk(mut chunk: AudioChunk, started_at: Instant) -> AudioChunk {
    let dur = (chunk.end_sec - chunk.start_sec).max(0.0);
    let end = started_at.elapsed().as_secs_f64();
    chunk.start_sec = (end - dur).max(0.0);
    chunk.end_sec = end;
    chunk
}

struct ActiveRecording {
    capture: Option<AudioCaptureHandle>,
    /// 相手側の取り込み。許可の確認を待つ間は空で、つながったら入る
    system_capture: Arc<Mutex<Option<SystemAudioCaptureHandle>>>,
    system_cancel: Arc<AtomicBool>,
    system_connect_join: Option<std::thread::JoinHandle<()>>,
    started_at: Instant,
    chunk_tx: Option<mpsc::SyncSender<TaggedAudioChunk>>,
    worker_join: Option<std::thread::JoinHandle<()>>,
    diarizer: Arc<Mutex<OnlineSpeakerDiarizer>>,
    unload_on_stop: bool,
    session_id: String,
    project_id: Option<String>,
}

/// リアルタイム録音・ファイル文字起こし・マイクテスト・モデルメモリ解放を統合管理するエンジン
#[derive(Clone)]
pub struct WhisperEngine {
    storage: StorageBridge,
    inner: Arc<WhisperEngineInner>,
}

struct WhisperEngineInner {
    loaded_model: Mutex<Option<(String, Arc<WhisperContext>)>>,
    recording: Mutex<Option<ActiveRecording>>,
    mic_test: Mutex<Option<AudioCaptureHandle>>,
    is_recording: AtomicBool,
    generation: AtomicU64,
    file_import_cancelled: AtomicBool,
    mic_gate: Arc<ChannelGate>,
    system_gate: Arc<ChannelGate>,
    /// 固有名詞のヒント。録音中に前提を書き足したら次の発話から使う
    context_prompt: Arc<Mutex<Option<String>>>,
}

impl WhisperEngine {
    pub fn new(storage: StorageBridge) -> Self {
        Self {
            storage,
            inner: Arc::new(WhisperEngineInner {
                loaded_model: Mutex::new(None),
                recording: Mutex::new(None),
                mic_test: Mutex::new(None),
                is_recording: AtomicBool::new(false),
                generation: AtomicU64::new(0),
                file_import_cancelled: AtomicBool::new(false),
                mic_gate: Arc::new(ChannelGate::default()),
                system_gate: Arc::new(ChannelGate::default()),
                context_prompt: Arc::new(Mutex::new(None)),
            }),
        }
    }

    pub fn is_model_loaded(&self) -> bool {
        self.inner.loaded_model.lock().unwrap().is_some()
    }

    pub fn is_recording_active(&self) -> bool {
        self.inner.is_recording.load(Ordering::SeqCst)
    }

    /// モデルメモリを即座に drop して解放する（重い Metal / CPU 解放はロック外で実行）
    pub fn unload_model(&self) {
        let prev = {
            let mut guard = self.inner.loaded_model.lock().unwrap();
            guard.take()
        };
        drop(prev);
    }

    /// 自分（"mic"）／通話相手（"system"）の片方だけ、記録を止める・再開する。
    /// 押した時点でまだ文字になっていない音も捨てる
    pub fn set_channel_mute(&self, channel: &str, muted: bool) -> bool {
        match channel {
            "mic" => self.inner.mic_gate.set_muted(muted),
            "system" => self.inner.system_gate.set_muted(muted),
            _ => return false,
        }
        true
    }

    pub fn set_context_prompt(&self, prompt: Option<String>) {
        *self.inner.context_prompt.lock().unwrap() = prompt;
    }

    pub fn cancel_file_import(&self) {
        self.inner.file_import_cancelled.store(true, Ordering::SeqCst);
    }

    /// 録音中のオンライン声紋クラスタの話者名をリアルタイム更新する
    pub fn rename_active_speaker(&self, speaker_id: &str, new_name: &str) -> bool {
        if let Ok(guard) = self.inner.recording.lock() {
            if let Some(ref rec) = *guard {
                if let Ok(mut d) = rec.diarizer.lock() {
                    return d.rename_speaker(speaker_id, new_name);
                }
            }
        }
        false
    }

    /// 設定画面のマイクテスト開始（リアルタイム音量バー用）
    pub fn start_mic_test<FLevel>(
        &self,
        device_uid: Option<String>,
        on_level: FLevel,
    ) -> Result<(), String>
    where
        FLevel: Fn(AudioLevelFrame) + Send + Sync + 'static,
    {
        self.stop_mic_test();
        if self.is_recording_active() {
            // 録音中は既存の録音ストリームがレベルを配信しているため二重起動しない
            return Ok(());
        }
        let handle = AudioCaptureHandle::start(
            device_uid,
            0.010,
            0.7,
            8.0,
            None,
            on_level,
            |_| {},
        )?;
        *self.inner.mic_test.lock().unwrap() = Some(handle);
        Ok(())
    }

    pub fn stop_mic_test(&self) {
        if let Some(handle) = self.inner.mic_test.lock().unwrap().take() {
            let _ = handle.stop();
        }
    }

    /// モデルを取得（未DLなら自動ダウンロード）して WhisperContext をロード
    async fn ensure_model_loaded<FState>(
        &self,
        preferred_filename: &str,
        project_id: Option<String>,
        session_id: Option<String>,
        on_state: Arc<FState>,
    ) -> Result<(String, Arc<WhisperContext>), String>
    where
        FState: Fn(WhisperStateEvent) + Send + Sync + 'static,
    {
        // 既にロード済みなら再利用
        if let Some((name, ctx)) = self.inner.loaded_model.lock().unwrap().clone() {
            if name == preferred_filename || preferred_filename.is_empty() {
                return Ok((name, ctx));
            }
        }

        let (model_path, model_name) =
            if let Some(found) = resolve_installed_model_path(&self.storage, preferred_filename) {
                found
            } else {
                // 未取得時は選択モデル（または推奨 Large v3 Turbo Q5）をダウンロード
                let target_name = if model_catalog().iter().any(|m| m.filename == preferred_filename)
                {
                    preferred_filename.to_string()
                } else {
                    recommended_model_filename()
                };
                on_state(WhisperStateEvent {
                    state: "downloading".to_string(),
                    message: format!("音声モデル {} をダウンロード中…", target_name),
                    progress: Some(0.0),
                    model_name: Some(target_name.clone()),
                    project_id: project_id.clone(),
                    session_id: session_id.clone(),
                    needs_system_audio_permission: None,
                    system_audio: None,
                });
                let st_cb = Arc::clone(&on_state);
                let tn_cb = target_name.clone();
                let pid_cb = project_id.clone();
                let sid_cb = session_id.clone();
                let downloaded = download_model_with_progress(&self.storage, &target_name, move |frac, _, _| {
                    st_cb(WhisperStateEvent {
                        state: "downloading".to_string(),
                        message: format!("音声モデルを取得中 ({}%)…", (frac * 100.0).round() as i32),
                        progress: Some(frac),
                        model_name: Some(tn_cb.clone()),
                        project_id: pid_cb.clone(),
                        session_id: sid_cb.clone(),
                        needs_system_audio_permission: None,
                        system_audio: None,
                    });
                })
                .await?;
                (downloaded, target_name)
            };

        on_state(WhisperStateEvent {
            state: "loading".to_string(),
            message: format!("音声モデルを読み込み中 ({})…", model_name),
            progress: None,
            model_name: Some(model_name.clone()),
            project_id,
            session_id,
            needs_system_audio_permission: None,
            system_audio: None,
        });

        let mp = model_path.clone();
        let ctx = tokio::task::spawn_blocking(move || load_whisper_context(&mp))
            .await
            .map_err(|e| format!("モデル読込タスク失敗: {}", e))??;

        let arc_ctx = Arc::new(ctx);
        *self.inner.loaded_model.lock().unwrap() = Some((model_name.clone(), Arc::clone(&arc_ctx)));
        Ok((model_name, arc_ctx))
    }

    /// リアルタイムマイク録音＋オンデバイス文字起こし開始（世代IDで停止競合を完全防止: CQ07）
    pub async fn start_recording<FState, FLevel, FTranscript>(
        &self,
        opts: RecordingOptions,
        on_state: FState,
        on_level: FLevel,
        on_transcript: FTranscript,
    ) -> Result<String, String>
    where
        FState: Fn(WhisperStateEvent) + Send + Sync + 'static,
        FLevel: Fn(AudioLevelFrame) + Send + Sync + 'static,
        FTranscript: Fn(TranscriptEvent) + Send + Sync + 'static,
    {
        self.stop_mic_test();
        let my_gen = self.inner.generation.fetch_add(1, Ordering::SeqCst) + 1;
        self.inner.mic_gate.set_muted(opts.mic_muted);
        self.inner.system_gate.set_muted(opts.system_muted);
        let on_state = Arc::new(on_state);
        let on_level = Arc::new(on_level);
        let on_transcript = Arc::new(on_transcript);

        let (model_name, ctx) = self
            .ensure_model_loaded(
                &opts.model_filename,
                opts.project_id.clone(),
                Some(opts.session_id.clone()),
                Arc::clone(&on_state),
            )
            .await?;

        // 準備中に stopRecording が呼ばれていたら即中断（CQ07）
        if self.inner.generation.load(Ordering::SeqCst) != my_gen {
            if opts.unload_model_on_stop {
                self.unload_model();
            }
            return Err("CANCELLED".to_string());
        }

        // 有界キュー（最大 16 チャンク）で2系統独立チャンクをシリアル推論するワーカーを起動
        let (chunk_tx, chunk_rx) = mpsc::sync_channel::<TaggedAudioChunk>(16);
        let tx_for_mic = chunk_tx.clone();
        let project_id = opts.project_id.clone();
        let session_id = opts.session_id.clone();
        let tr_cb = Arc::clone(&on_transcript);

        let is_meeting_mode = opts.recording_mode == "meeting";
        let self_name = if opts.self_speaker_name.trim().is_empty() {
            "自分".to_string()
        } else {
            opts.self_speaker_name.trim().to_string()
        };
        let diarize_enabled = opts.diarize_speakers;
        let diarizer_prefix = if is_meeting_mode { "相手" } else { "話者" };
        let diarizer = Arc::new(Mutex::new(OnlineSpeakerDiarizer::new(
            diarizer_prefix,
            &opts.diarize_sensitivity,
            opts.speaker_profiles.clone(),
        )));
        let diarizer_worker = Arc::clone(&diarizer);
        self.set_context_prompt(opts.context_prompt.clone());
        let context_prompt_worker = Arc::clone(&self.inner.context_prompt);
        let mic_gate = Arc::clone(&self.inner.mic_gate);
        let system_gate = Arc::clone(&self.inner.system_gate);

        let worker_join = std::thread::Builder::new()
            .name("scriptmap-whisper-worker".to_string())
            .spawn(move || {
                while let Ok(tagged) = chunk_rx.recv() {
                    let chunk = tagged.chunk;
                    let gate = match tagged.channel {
                        AudioChannel::Mic => &mic_gate,
                        AudioChannel::System => &system_gate,
                    };
                    // ミュートより前に切り出して待っていた音は、推論せずに捨てる
                    if !gate.accepts(chunk.epoch) {
                        continue;
                    }
                    let prompt = context_prompt_worker.lock().unwrap().clone();
                    if let Ok(text) = infer_chunk_ja(&ctx, &chunk.samples, prompt.as_deref()) {
                        // 推論している間にミュートされた分も出さない
                        if !text.is_empty() && gate.accepts(chunk.epoch) {
                            let (speaker, speaker_id, channel, profile) = match tagged.channel {
                                AudioChannel::Mic => {
                                    if is_meeting_mode {
                                        // MTG分離モード: マイク＝自分確定
                                        (self_name.clone(), "self".to_string(), "mic".to_string(), None)
                                    } else if diarize_enabled {
                                        // マイクのみ対面収録＋声紋分離ON: 声質ごとに 話者 1 / 話者 2 へ自動分離
                                        let res = diarizer_worker.lock().unwrap().assign_chunk(&chunk.samples);
                                        (res.speaker_name, res.speaker_id, "mic".to_string(), res.profile)
                                    } else {
                                        (self_name.clone(), "self".to_string(), "mic".to_string(), None)
                                    }
                                }
                                AudioChannel::System => {
                                    if diarize_enabled {
                                        // 相手チャンネル: 声紋クラスタリングで 相手 1 / 相手 2（または記憶済み実名）へ自動分類
                                        let res = diarizer_worker.lock().unwrap().assign_chunk(&chunk.samples);
                                        (res.speaker_name, res.speaker_id, "system".to_string(), res.profile)
                                    } else {
                                        ("相手".to_string(), "spk-1".to_string(), "system".to_string(), None)
                                    }
                                }
                            };
                            tr_cb(TranscriptEvent {
                                text,
                                speaker,
                                speaker_id,
                                channel,
                                chunk_start_sec: chunk.start_sec,
                                chunk_end_sec: chunk.end_sec,
                                project_id: project_id.clone(),
                                session_id: Some(session_id.clone()),
                                speaker_profile: profile,
                            });
                        }
                    }
                }
            })
            .map_err(|e| format!("推論ワーカーの起動に失敗しました: {}", e))?;

        // システム音声（相手チャンネル）のリアルタイム音量共有用アトミック変数
        let sys_level_bits = Arc::new(AtomicU32::new(0.0f32.to_bits()));
        let sys_level_for_mic = Arc::clone(&sys_level_bits);
        let sys_active_frames = Arc::new(AtomicU64::new(0));
        let sys_active_for_mic = Arc::clone(&sys_active_frames);
        // 相手の音が最後に届いた時刻（録音開始からのミリ秒 + 1。0 は取り込み前）
        let started_at = Instant::now();
        let sys_heard_ms = Arc::new(AtomicU64::new(0));
        let sys_heard_for_mic = Arc::clone(&sys_heard_ms);
        let sys_gate_for_mic = Arc::clone(&self.inner.system_gate);

        let lv_cb = Arc::clone(&on_level);
        let capture = match AudioCaptureHandle::start(
            opts.device_uid.clone(),
            opts.threshold,
            opts.silence_sec,
            opts.max_chunk_sec,
            Some(Arc::clone(&self.inner.mic_gate)),
            move |mut frame| {
                let now_ms = started_at.elapsed().as_millis() as u64 + 1;
                if sys_gate_for_mic.is_muted() {
                    // 相手をミュート中は「届いていない」と数えず、解除した時点から数え直す
                    if sys_heard_for_mic.load(Ordering::Relaxed) > 0 {
                        sys_heard_for_mic.store(now_ms, Ordering::Relaxed);
                    }
                    frame.system_level = 0.0;
                } else {
                    frame.system_level = f32::from_bits(sys_level_for_mic.load(Ordering::Relaxed));
                    let heard = sys_heard_for_mic.load(Ordering::Relaxed);
                    if heard > 0 {
                        frame.system_silence_sec = Some(now_ms.saturating_sub(heard) as f64 / 1000.0);
                    }
                }
                // 相手が話している間は、自分が黙っていてもマイクの無音警告を出さない
                if frame.system_level > 0.08 {
                    frame.silence_sec = 0.0;
                } else if sys_active_for_mic.load(Ordering::Relaxed) > 0 {
                    sys_active_for_mic.fetch_sub(1, Ordering::Relaxed);
                    frame.silence_sec = 0.0;
                }
                lv_cb(frame);
            },
            move |chunk| {
                let _ = tx_for_mic.try_send(TaggedAudioChunk {
                    channel: AudioChannel::Mic,
                    chunk,
                });
            },
        ) {
            Ok(cap) => cap,
            Err(e) => {
                drop(chunk_tx);
                let _ = worker_join.join();
                if opts.unload_model_on_stop {
                    self.unload_model();
                }
                return Err(e);
            }
        };

        // 相手側の取り込みは別スレッドでつなぐ。許可の確認に時間がかかってもマイクの録音は進み、
        // 許可されたら途中から相手側も入る。失敗してもマイクの録音は止めない
        let system_slot: Arc<Mutex<Option<SystemAudioCaptureHandle>>> = Arc::new(Mutex::new(None));
        let system_cancel = Arc::new(AtomicBool::new(false));
        let mut system_connect_join = None;
        if is_meeting_mode {
            let tx_for_sys = chunk_tx.clone();
            let slot = Arc::clone(&system_slot);
            let cancel = Arc::clone(&system_cancel);
            let sys_opts = SystemAudioOptions {
                threshold: opts.threshold,
                silence_sec: opts.silence_sec,
                max_chunk_sec: opts.max_chunk_sec,
                gate: Arc::clone(&self.inner.system_gate),
                cancel: Arc::clone(&system_cancel),
                helper_override: None,
            };
            let state_cb = Arc::clone(&on_state);
            let make_event = {
                let model_name = model_name.clone();
                let project_id = opts.project_id.clone();
                let session_id = opts.session_id.clone();
                move |status: &str, message: String, needs_permission: bool| WhisperStateEvent {
                    state: "systemAudio".to_string(),
                    message,
                    progress: None,
                    model_name: Some(model_name.clone()),
                    project_id: project_id.clone(),
                    session_id: Some(session_id.clone()),
                    needs_system_audio_permission: Some(needs_permission),
                    system_audio: Some(status.to_string()),
                }
            };
            system_connect_join = std::thread::Builder::new()
                .name("scriptmap-sysaudio-connect".to_string())
                .spawn(move || {
                    let sys_lv_setter = Arc::clone(&sys_level_bits);
                    let heard_setter = Arc::clone(&sys_heard_ms);
                    let res = SystemAudioCaptureHandle::start(
                        sys_opts,
                        || {
                            state_cb(make_event(
                                "waiting",
                                "macOS の確認画面で「許可」を押すと、通話相手の音も録れます。いまはマイクだけ録音しています".to_string(),
                                true,
                            ));
                        },
                        move |frame| {
                            sys_lv_setter.store(frame.level.to_bits(), Ordering::Relaxed);
                            if frame.level > 0.08 {
                                sys_active_frames.store(20, Ordering::Relaxed);
                            }
                            if frame.rms > 0.0 && frame.silence_sec == 0.0 {
                                heard_setter
                                    .store(started_at.elapsed().as_millis() as u64 + 1, Ordering::Relaxed);
                            }
                        },
                        move |chunk| {
                            let _ = tx_for_sys.try_send(TaggedAudioChunk {
                                channel: AudioChannel::System,
                                chunk: align_system_chunk(chunk, started_at),
                            });
                        },
                    );
                    match res {
                        Ok(handle) if cancel.load(Ordering::SeqCst) => {
                            let _ = handle.stop();
                        }
                        Ok(handle) => {
                            sys_heard_ms
                                .store(started_at.elapsed().as_millis() as u64 + 1, Ordering::Relaxed);
                            let label = handle.backend_label.clone();
                            *slot.lock().unwrap() = Some(handle);
                            state_cb(make_event("active", label, false));
                        }
                        Err(_) if cancel.load(Ordering::SeqCst) => {}
                        Err(unavail) => {
                            state_cb(make_event("failed", unavail.reason, unavail.needs_permission));
                        }
                    }
                })
                .ok();
        }

        self.inner.is_recording.store(true, Ordering::SeqCst);
        *self.inner.recording.lock().unwrap() = Some(ActiveRecording {
            capture: Some(capture),
            system_capture: system_slot,
            system_cancel,
            system_connect_join,
            started_at,
            chunk_tx: Some(chunk_tx),
            worker_join: Some(worker_join),
            diarizer,
            unload_on_stop: opts.unload_model_on_stop,
            session_id: opts.session_id.clone(),
            project_id: opts.project_id.clone(),
        });

        on_state(WhisperStateEvent {
            state: "recording".to_string(),
            message: format!("録音中 ({})", model_name),
            progress: None,
            model_name: Some(model_name.clone()),
            project_id: opts.project_id,
            session_id: Some(opts.session_id),
            needs_system_audio_permission: None,
            system_audio: None,
        });

        Ok(model_name)
    }

    /// 録音を安全に停止し、末尾発話を処理後にモデルメモリを解放する
    pub async fn stop_recording<FState>(&self, on_state: FState)
    where
        FState: Fn(WhisperStateEvent) + Send + Sync + 'static,
    {
        // 準備中の startRecording を中断させる（CQ07）
        self.inner.generation.fetch_add(1, Ordering::SeqCst);
        self.inner.is_recording.store(false, Ordering::SeqCst);

        let active = self.inner.recording.lock().unwrap().take();
        let engine = self.clone();
        let mut sid = None;
        let mut pid = None;

        if let Some(mut rec) = active {
            sid = Some(rec.session_id.clone());
            pid = rec.project_id.clone();
            let unload = rec.unload_on_stop;
            let _ = tokio::task::spawn_blocking(move || {
                if let Some(cap) = rec.capture.take() {
                    if let Some(last_chunk) = cap.stop() {
                        if let Some(ref tx) = rec.chunk_tx {
                            let _ = tx.try_send(TaggedAudioChunk {
                                channel: AudioChannel::Mic,
                                chunk: last_chunk,
                            });
                        }
                    }
                }
                // 許可待ちのままなら打ち切り、つなぎ終わるのを待ってから片付ける
                rec.system_cancel.store(true, Ordering::SeqCst);
                if let Some(j) = rec.system_connect_join.take() {
                    let _ = j.join();
                }
                let sys_cap = rec.system_capture.lock().unwrap().take();
                if let Some(sys_cap) = sys_cap {
                    if let Some(last_sys_chunk) = sys_cap.stop() {
                        let last_sys_chunk = align_system_chunk(last_sys_chunk, rec.started_at);
                        if let Some(ref tx) = rec.chunk_tx {
                            let _ = tx.try_send(TaggedAudioChunk {
                                channel: AudioChannel::System,
                                chunk: last_sys_chunk,
                            });
                        }
                    }
                }
                // チャネルを閉じてワーカー完了を待機
                drop(rec.chunk_tx.take());
                if let Some(j) = rec.worker_join.take() {
                    let _ = j.join();
                }
                if unload {
                    engine.unload_model();
                }
            })
            .await;
        } else {
            self.unload_model();
        }

        on_state(WhisperStateEvent {
            state: "stopped".to_string(),
            message: "録音を停止しました".to_string(),
            progress: None,
            model_name: None,
            project_id: pid,
            session_id: sid,
            needs_system_audio_permission: None,
            system_audio: None,
        });
    }

    /// 音声ファイル（WAV / MP3 / M4A 等）をチャンク逐次推論し、完了・エラー問わずモデルを解放（CQ09 / CQ13）
    pub async fn transcribe_audio_file<FProgress, FSegment>(
        &self,
        path: PathBuf,
        preferred_model: String,
        chunk_duration_sec: f64,
        unload_after: bool,
        on_progress: FProgress,
        on_segment: FSegment,
    ) -> Result<(String, usize, String), String>
    where
        FProgress: Fn(f64, String) + Send + Sync + 'static,
        FSegment: Fn(String, f64, f64) + Send + Sync + 'static,
    {
        self.inner
            .file_import_cancelled
            .store(false, Ordering::SeqCst);

        let on_progress = Arc::new(on_progress);
        let on_segment = Arc::new(on_segment);
        let prog_for_load = Arc::clone(&on_progress);

        let (model_name, ctx) = self
            .ensure_model_loaded(
                &preferred_model,
                None,
                None,
                Arc::new(move |ev: WhisperStateEvent| {
                    prog_for_load(ev.progress.unwrap_or(0.05) * 0.2, ev.message);
                }),
            )
            .await?;

        let total_dur = probe_audio_duration_sec(&path).unwrap_or(0.0);
        let cancelled_flag = Arc::clone(&self.inner);
        let prog_cb = Arc::clone(&on_progress);
        let seg_cb = Arc::clone(&on_segment);

        let res = tokio::task::spawn_blocking(move || -> Result<(usize, String), String> {
            let mut count = 0usize;
            let mut full_text = String::new();
            stream_decode_audio_file_chunks(&path, chunk_duration_sec, |samples, start, end| {
                if cancelled_flag.file_import_cancelled.load(Ordering::SeqCst) {
                    return Err("CANCELLED".to_string());
                }
                let text = infer_chunk_ja(&ctx, samples, None)?;
                if !text.is_empty() {
                    count += 1;
                    if !full_text.is_empty() {
                        full_text.push(' ');
                    }
                    full_text.push_str(&text);
                    seg_cb(text, start, end);
                }
                let frac = if total_dur > 0.1 {
                    (0.2 + 0.8 * (end / total_dur)).clamp(0.2, 0.99)
                } else {
                    0.5
                };
                prog_cb(frac, format!("文字起こし中 ({:.0}秒付近)…", end));
                Ok(())
            })?;
            Ok((count, full_text))
        })
        .await
        .map_err(|e| format!("音声ファイル推論タスク失敗: {}", e));

        // 正常・エラー・キャンセルいずれの場合も必ずモデルを解放（CQ13）
        if unload_after {
            self.unload_model();
        }

        let (count, full_text) = res??;
        on_progress(1.0, "文字起こしが完了しました".to_string());
        Ok((model_name, count, full_text))
    }

    /// 音声ファイル文字起こし（声紋クラスタリング話者分離＋案件コンテキストヒント対応版）
    pub async fn transcribe_audio_file_diarized<FProgress, FSegment>(
        &self,
        path: PathBuf,
        preferred_model: String,
        chunk_duration_sec: f64,
        diarize: bool,
        diarize_sensitivity: String,
        seed_profiles: Vec<SpeakerProfile>,
        context_prompt: Option<String>,
        unload_after: bool,
        on_progress: FProgress,
        on_segment: FSegment,
    ) -> Result<(String, usize, String), String>
    where
        FProgress: Fn(f64, String) + Send + Sync + 'static,
        FSegment: Fn(String, String, String, Option<SpeakerProfile>, f64, f64) + Send + Sync + 'static,
    {
        self.inner
            .file_import_cancelled
            .store(false, Ordering::SeqCst);

        let on_progress = Arc::new(on_progress);
        let on_segment = Arc::new(on_segment);
        let prog_for_load = Arc::clone(&on_progress);

        let (model_name, ctx) = self
            .ensure_model_loaded(
                &preferred_model,
                None,
                None,
                Arc::new(move |ev: WhisperStateEvent| {
                    prog_for_load(ev.progress.unwrap_or(0.05) * 0.2, ev.message);
                }),
            )
            .await?;

        let total_dur = probe_audio_duration_sec(&path).unwrap_or(0.0);
        let default_speaker = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("音声ファイル")
            .to_string();
        let cancelled_flag = Arc::clone(&self.inner);
        let prog_cb = Arc::clone(&on_progress);
        let seg_cb = Arc::clone(&on_segment);

        let res = tokio::task::spawn_blocking(move || -> Result<(usize, String), String> {
            let mut count = 0usize;
            let mut full_text = String::new();
            let mut diarizer = OnlineSpeakerDiarizer::new("話者", &diarize_sensitivity, seed_profiles);

            stream_decode_audio_file_chunks(&path, chunk_duration_sec, |samples, start, end| {
                if cancelled_flag.file_import_cancelled.load(Ordering::SeqCst) {
                    return Err("CANCELLED".to_string());
                }
                let text = infer_chunk_ja(&ctx, samples, context_prompt.as_deref())?;
                if !text.is_empty() {
                    count += 1;
                    if !full_text.is_empty() {
                        full_text.push(' ');
                    }
                    full_text.push_str(&text);
                    if diarize {
                        let d = diarizer.assign_chunk(samples);
                        seg_cb(text, d.speaker_name, d.speaker_id, d.profile, start, end);
                    } else {
                        seg_cb(text, default_speaker.clone(), "file".to_string(), None, start, end);
                    }
                }
                let frac = if total_dur > 0.1 {
                    (0.2 + 0.8 * (end / total_dur)).clamp(0.2, 0.99)
                } else {
                    0.5
                };
                prog_cb(frac, format!("文字起こし中 ({:.0}秒付近)…", end));
                Ok(())
            })?;
            Ok((count, full_text))
        })
        .await
        .map_err(|e| format!("音声ファイル推論タスク失敗: {}", e));

        if unload_after {
            self.unload_model();
        }

        let (count, full_text) = res??;
        on_progress(1.0, "文字起こしが完了しました".to_string());
        Ok((model_name, count, full_text))
    }

    /// Zoom 個別録音フォルダ（話者ごとの複数音声トラック）を一括文字起こし＆タイムスタンプ順統合ソート
    /// 処理完了・キャンセル・エラー時は必ず WhisperContext を即解放する（unloaded = true）
    pub async fn transcribe_zoom_tracks<FProgress>(
        &self,
        paths: Vec<PathBuf>,
        preferred_model: String,
        chunk_duration_sec: f64,
        context_prompt: Option<String>,
        unload_after: bool,
        on_progress: FProgress,
    ) -> Result<(String, Vec<ZoomMergedSegment>, Vec<String>), String>
    where
        FProgress: Fn(f64, String) + Send + Sync + 'static,
    {
        if paths.is_empty() {
            return Err("取り込む音声ファイルが見つかりませんでした".to_string());
        }
        self.inner
            .file_import_cancelled
            .store(false, Ordering::SeqCst);

        let on_progress = Arc::new(on_progress);
        let prog_for_load = Arc::clone(&on_progress);

        let (model_name, ctx) = self
            .ensure_model_loaded(
                &preferred_model,
                None,
                None,
                Arc::new(move |ev: WhisperStateEvent| {
                    prog_for_load(ev.progress.unwrap_or(0.05) * 0.15, ev.message);
                }),
            )
            .await?;

        let cancelled_flag = Arc::clone(&self.inner);
        let prog_cb = Arc::clone(&on_progress);

        let res = tokio::task::spawn_blocking(
            move || -> Result<(Vec<ZoomMergedSegment>, Vec<String>), String> {
                let total_tracks = paths.len();
                let mut merged: Vec<ZoomMergedSegment> = Vec::new();
                let mut speaker_names: Vec<String> = Vec::new();

                for (t_idx, path) in paths.iter().enumerate() {
                    if cancelled_flag.file_import_cancelled.load(Ordering::SeqCst) {
                        return Err("CANCELLED".to_string());
                    }
                    let speaker_name = extract_zoom_speaker_name(path);
                    let speaker_id = format!("zoom-{}", t_idx + 1);
                    if !speaker_names.contains(&speaker_name) {
                        speaker_names.push(speaker_name.clone());
                    }
                    let source_file = path
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("track")
                        .to_string();
                    let track_dur = probe_audio_duration_sec(path).unwrap_or(0.0);
                    let base_frac = 0.15 + 0.85 * (t_idx as f64 / total_tracks as f64);
                    let span_frac = 0.85 / (total_tracks as f64);

                    prog_cb(
                        base_frac,
                        format!(
                            "Zoom 個別トラック ({}/{})「{}」を文字起こし中…",
                            t_idx + 1,
                            total_tracks,
                            speaker_name
                        ),
                    );

                    // VAD 風の無音スキップ＋タイムスタンプ保持しつつチャンク文字起こし
                    stream_decode_audio_file_chunks(
                        path,
                        chunk_duration_sec.clamp(5.0, 20.0),
                        |samples, start, end| {
                            if cancelled_flag.file_import_cancelled.load(Ordering::SeqCst) {
                                return Err("CANCELLED".to_string());
                            }
                            // 無音チャンクは高速スキップ（Zoom 個別トラックは他者が話している間ほぼ無音）
                            let rms = {
                                let sum_sq: f64 = samples.iter().map(|&x| (x as f64) * (x as f64)).sum();
                                (sum_sq / (samples.len().max(1) as f64)).sqrt() as f32
                            };
                            if rms >= 0.004 {
                                let text = infer_chunk_ja(&ctx, samples, context_prompt.as_deref())?;
                                if !text.is_empty() {
                                    merged.push(ZoomMergedSegment {
                                        text,
                                        speaker: speaker_name.clone(),
                                        speaker_id: speaker_id.clone(),
                                        source_file: source_file.clone(),
                                        chunk_start_sec: start,
                                        chunk_end_sec: end,
                                    });
                                }
                            }
                            let sub = if track_dur > 0.1 {
                                (end / track_dur).clamp(0.0, 1.0)
                            } else {
                                0.5
                            };
                            prog_cb(
                                (base_frac + span_frac * sub).clamp(0.15, 0.99),
                                format!(
                                    "Zoom ({}/{})「{}」{:.0}秒付近…",
                                    t_idx + 1,
                                    total_tracks,
                                    speaker_name,
                                    end
                                ),
                            );
                            Ok(())
                        },
                    )?;
                }

                // 全トラックの発話をタイムスタンプ昇順で統合ソート（同時刻は元順序を維持）
                merged.sort_by(|a, b| {
                    a.chunk_start_sec
                        .partial_cmp(&b.chunk_start_sec)
                        .unwrap_or(std::cmp::Ordering::Equal)
                        .then_with(|| {
                            a.chunk_end_sec
                                .partial_cmp(&b.chunk_end_sec)
                                .unwrap_or(std::cmp::Ordering::Equal)
                        })
                });
                Ok((merged, speaker_names))
            },
        )
        .await
        .map_err(|e| format!("Zoom 個別録音一括文字起こしタスク失敗: {}", e));

        // 処理完了・キャンセル・エラーを問わず必ずモデルメモリを即解放
        if unload_after {
            self.unload_model();
        }

        let (merged, speakers) = res??;
        on_progress(1.0, "Zoom 個別録音の統合文字起こしが完了しました".to_string());
        Ok((model_name, merged, speakers))
    }
}
