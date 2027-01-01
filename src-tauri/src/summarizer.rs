// クロスプラットフォーム AI 要約エンジン（Claude CLI / Anthropic API / OpenAI API / 日本語ローカル圧縮）

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::sync::{watch, Mutex};

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone)]
pub struct SummaryOptions {
    /// "claude-sonnet" | "claude-haiku" | "anthropic-api" | "openai-api" | "local"
    pub engine: String,
    pub model: String,
    pub min_chars: i32,
    pub max_chars: i32,
    pub style: String, // "headline" | "sentence" | "question"
    pub custom_instruction: String,
    pub timeout_sec: u64,
    pub fallback_to_local: bool,
    pub operation_id: Option<String>,
    pub anthropic_api_key: String,
    pub openai_api_key: String,
    pub api_model: String,
    /// 案件の前提（build_meeting_context_block の結果。空なら使わない）
    pub context_block: String,
}

impl Default for SummaryOptions {
    fn default() -> Self {
        Self {
            engine: "claude-sonnet".to_string(),
            model: "sonnet".to_string(),
            min_chars: 15,
            max_chars: 25,
            style: "headline".to_string(),
            custom_instruction: String::new(),
            timeout_sec: 15,
            fallback_to_local: true,
            operation_id: None,
            anthropic_api_key: String::new(),
            openai_api_key: String::new(),
            api_model: String::new(),
            context_block: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SummaryResult {
    pub summary: String,
    pub engine: String,
    pub state: String, // "completed" | "cancelled" | "timedOut" | "failed"
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_message: Option<String>,
}

struct RegistryState {
    cancels: HashMap<String, watch::Sender<bool>>,
    cancelled_ids: HashSet<String>,
}

#[derive(Clone)]
pub struct Summarizer {
    registry: Arc<Mutex<RegistryState>>,
    http: reqwest::Client,
}

impl Summarizer {
    pub fn new() -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(45))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            registry: Arc::new(Mutex::new(RegistryState {
                cancels: HashMap::new(),
                cancelled_ids: HashSet::new(),
            })),
            http,
        }
    }

    /// インストール済みの claude CLI パスを探索（Mac / Windows 共通）
    pub fn find_claude_path() -> Option<PathBuf> {
        crate::ai_harness::AiHarness::find_cli_binary("claude")
    }

    pub fn is_claude_available(&self) -> bool {
        Self::find_claude_path().is_some()
    }

    pub async fn cancel_operation(&self, operation_id: &str) {
        let mut reg = self.registry.lock().await;
        reg.cancelled_ids.insert(operation_id.to_string());
        if let Some(tx) = reg.cancels.remove(operation_id) {
            let _ = tx.send(true);
        }
    }

    pub async fn cancel_all(&self) {
        let mut reg = self.registry.lock().await;
        let ids: Vec<String> = reg.cancels.keys().cloned().collect();
        for id in ids {
            reg.cancelled_ids.insert(id.clone());
            if let Some(tx) = reg.cancels.remove(&id) {
                let _ = tx.send(true);
            }
        }
    }

    pub async fn summarize(&self, text: &str, opts: SummaryOptions) -> SummaryResult {
        let cleaned = text.trim();
        if cleaned.is_empty() {
            return SummaryResult {
                summary: "メモ".to_string(),
                engine: "local-fallback".to_string(),
                state: "completed".to_string(),
                error_message: None,
            };
        }

        let bounded_max = opts.max_chars.clamp(12, 48);
        let bounded_min = opts.min_chars.clamp(8, bounded_max - 2);
        let bounded_timeout = opts.timeout_sec.clamp(5, 45);
        let op_id = opts
            .operation_id
            .clone()
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());

        if opts.engine == "local" {
            return SummaryResult {
                summary: Self::local_japanese_fallback(cleaned, bounded_max),
                engine: "local-fallback".to_string(),
                state: "completed".to_string(),
                error_message: None,
            };
        }

        let prompt = build_summary_prompt(
            cleaned,
            bounded_min,
            bounded_max,
            &opts.style,
            &opts.custom_instruction,
            &opts.context_block,
        );

        // キャンセル監視チャネルを登録
        let mut cancel_rx = {
            let mut reg = self.registry.lock().await;
            if reg.cancelled_ids.contains(&op_id) {
                reg.cancelled_ids.remove(&op_id);
                return SummaryResult {
                    summary: cleaned.to_string(),
                    engine: "raw".to_string(),
                    state: "cancelled".to_string(),
                    error_message: None,
                };
            }
            let (tx, rx) = watch::channel(false);
            reg.cancels.insert(op_id.clone(), tx);
            rx
        };

        let result = match opts.engine.as_str() {
            "anthropic-api" => {
                self.summarize_anthropic_api(
                    &prompt,
                    &opts.anthropic_api_key,
                    &opts.api_model,
                    bounded_max,
                    bounded_timeout,
                    &mut cancel_rx,
                )
                .await
            }
            "openai-api" => {
                self.summarize_openai_api(
                    &prompt,
                    &opts.openai_api_key,
                    &opts.api_model,
                    bounded_max,
                    bounded_timeout,
                    &mut cancel_rx,
                )
                .await
            }
            _ => {
                // claude CLI（sonnet / haiku）
                let norm_model = if opts.engine == "claude-haiku"
                    || opts.model.eq_ignore_ascii_case("haiku")
                    || opts.model.eq_ignore_ascii_case("claude-haiku")
                {
                    "haiku"
                } else {
                    "sonnet"
                };
                let engine_name = if norm_model == "haiku" {
                    "claude-haiku"
                } else {
                    "claude-sonnet"
                };

                if let Some(claude_path) = Self::find_claude_path() {
                    self.run_claude_cli(
                        &claude_path,
                        norm_model,
                        engine_name,
                        &prompt,
                        bounded_max,
                        bounded_timeout,
                        &mut cancel_rx,
                    )
                    .await
                } else if !opts.anthropic_api_key.trim().is_empty() {
                    self.summarize_anthropic_api(
                        &prompt,
                        &opts.anthropic_api_key,
                        &opts.api_model,
                        bounded_max,
                        bounded_timeout,
                        &mut cancel_rx,
                    )
                    .await
                } else if !opts.openai_api_key.trim().is_empty() {
                    self.summarize_openai_api(
                        &prompt,
                        &opts.openai_api_key,
                        &opts.api_model,
                        bounded_max,
                        bounded_timeout,
                        &mut cancel_rx,
                    )
                    .await
                } else {
                    Err(("failed".to_string(), "claude コマンドが見つかりません".to_string()))
                }
            }
        };

        // 登録解除 & 終了直前のキャンセル確認（CQ23）
        let was_cancelled = {
            let mut reg = self.registry.lock().await;
            reg.cancels.remove(&op_id);
            reg.cancelled_ids.remove(&op_id)
        };

        if was_cancelled {
            return SummaryResult {
                summary: cleaned.to_string(),
                engine: "raw".to_string(),
                state: "cancelled".to_string(),
                error_message: None,
            };
        }

        match result {
            Ok((summary, engine)) => SummaryResult {
                summary,
                engine,
                state: "completed".to_string(),
                error_message: None,
            },
            Err((state, msg)) => {
                if state == "cancelled" {
                    return SummaryResult {
                        summary: cleaned.to_string(),
                        engine: "raw".to_string(),
                        state: "cancelled".to_string(),
                        error_message: None,
                    };
                }
                if opts.fallback_to_local {
                    SummaryResult {
                        summary: Self::local_japanese_fallback(cleaned, bounded_max),
                        engine: "local-fallback".to_string(),
                        state: if state == "timedOut" {
                            "timedOut".to_string()
                        } else {
                            "completed".to_string()
                        },
                        error_message: Some(if state == "timedOut" {
                            "要約がタイムアウトしたためローカル要約に切り替えました".to_string()
                        } else {
                            msg
                        }),
                    }
                } else {
                    SummaryResult {
                        summary: cleaned.to_string(),
                        engine: "raw".to_string(),
                        state,
                        error_message: Some(msg),
                    }
                }
            }
        }
    }

    async fn run_claude_cli(
        &self,
        claude_path: &PathBuf,
        model: &str,
        engine_name: &str,
        prompt: &str,
        max_chars: i32,
        timeout_sec: u64,
        cancel_rx: &mut watch::Receiver<bool>,
    ) -> Result<(String, String), (String, String)> {
        let mut cmd = Command::new(claude_path);
        // 鉄則: --bare は OAuth/Keychain を無効化するため絶対につけない
        cmd.args([
            "-p",
            "--model",
            model,
            "--effort",
            "low",
            "--tools",
            "",
            "--disable-slash-commands",
            prompt,
        ]);
        cmd.current_dir(crate::storage::resolve_safe_temp_dir());
        cmd.stdin(Stdio::null());
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());
        cmd.kill_on_drop(true);

        // Windows で黒いコンソール窓を出さない
        #[cfg(target_os = "windows")]
        {
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        // macOS GUI (launchd) 起動時の USER / LOGNAME / LANG / PATH 欠落補完 ＆ 親 CLAUDECODE* 除去
        crate::ai_harness::apply_cli_process_env(&mut cmd);

        let mut child = cmd
            .spawn()
            .map_err(|e| ("failed".to_string(), format!("claude 起動失敗: {}", e)))?;

        let mut stdout_pipe = child.stdout.take();
        let mut stderr_pipe = child.stderr.take();

        let out_task = tokio::spawn(async move {
            let mut buf = Vec::new();
            if let Some(ref mut p) = stdout_pipe {
                let _ = p.take(256 * 1024).read_to_end(&mut buf).await;
            }
            buf
        });
        let err_task = tokio::spawn(async move {
            let mut buf = Vec::new();
            if let Some(ref mut p) = stderr_pipe {
                let _ = p.take(64 * 1024).read_to_end(&mut buf).await;
            }
            buf
        });

        let wait_fut = child.wait();
        let timeout_fut = tokio::time::sleep(Duration::from_secs(timeout_sec));

        tokio::select! {
            _ = cancel_rx.changed() => {
                let _ = child.kill().await;
                let _ = child.wait().await;
                return Err(("cancelled".to_string(), "キャンセルされました".to_string()));
            }
            _ = timeout_fut => {
                let _ = child.kill().await;
                let _ = child.wait().await;
                return Err(("timedOut".to_string(), "要約がタイムアウトしました".to_string()));
            }
            status_res = wait_fut => {
                let status = status_res.map_err(|e| ("failed".to_string(), e.to_string()))?;
                let out_bytes = out_task.await.unwrap_or_default();
                let _err_bytes = err_task.await.unwrap_or_default();
                if !status.success() {
                    return Err(("failed".to_string(), format!("claude 終了コード: {:?}", status.code())));
                }
                let raw = String::from_utf8_lossy(&out_bytes);
                let norm = normalize_llm_output(&raw, max_chars);
                if norm.is_empty() {
                    return Err(("failed".to_string(), "空の要約出力".to_string()));
                }
                Ok((norm, engine_name.to_string()))
            }
        }
    }

    async fn summarize_anthropic_api(
        &self,
        prompt: &str,
        api_key: &str,
        api_model: &str,
        max_chars: i32,
        timeout_sec: u64,
        cancel_rx: &mut watch::Receiver<bool>,
    ) -> Result<(String, String), (String, String)> {
        let key = api_key.trim();
        if key.is_empty() {
            return Err((
                "failed".to_string(),
                "Anthropic API キーが設定されていません".to_string(),
            ));
        }
        let model = if api_model.trim().is_empty() {
            "claude-sonnet-4-20250514"
        } else {
            api_model.trim()
        };
        let body = json!({
            "model": model,
            "max_tokens": 120,
            "messages": [{"role": "user", "content": prompt}]
        });

        let req_fut = self
            .http
            .post("https://api.anthropic.com/v1/messages")
            .header("x-api-key", key)
            .header("anthropic-version", "2023-06-01")
            .header("content-type", "application/json")
            .timeout(Duration::from_secs(timeout_sec))
            .json(&body)
            .send();

        tokio::select! {
            _ = cancel_rx.changed() => {
                Err(("cancelled".to_string(), "キャンセルされました".to_string()))
            }
            res = req_fut => {
                let resp = res.map_err(|e| {
                    if e.is_timeout() {
                        ("timedOut".to_string(), "Anthropic API タイムアウト".to_string())
                    } else {
                        ("failed".to_string(), format!("Anthropic API 接続エラー: {}", e))
                    }
                })?;
                if !resp.status().is_success() {
                    return Err(("failed".to_string(), format!("Anthropic API HTTP {}", resp.status())));
                }
                let v: serde_json::Value = resp.json().await.map_err(|e| ("failed".to_string(), e.to_string()))?;
                let raw = v["content"][0]["text"].as_str().unwrap_or("");
                let norm = normalize_llm_output(raw, max_chars);
                if norm.is_empty() {
                    return Err(("failed".to_string(), "Anthropic API から空の応答".to_string()));
                }
                Ok((norm, "anthropic-api".to_string()))
            }
        }
    }

    async fn summarize_openai_api(
        &self,
        prompt: &str,
        api_key: &str,
        api_model: &str,
        max_chars: i32,
        timeout_sec: u64,
        cancel_rx: &mut watch::Receiver<bool>,
    ) -> Result<(String, String), (String, String)> {
        let key = api_key.trim();
        if key.is_empty() {
            return Err((
                "failed".to_string(),
                "OpenAI API キーが設定されていません".to_string(),
            ));
        }
        let model = if api_model.trim().is_empty() {
            "gpt-4o-mini"
        } else {
            api_model.trim()
        };
        let body = json!({
            "model": model,
            "max_tokens": 120,
            "messages": [{"role": "user", "content": prompt}]
        });

        let req_fut = self
            .http
            .post("https://api.openai.com/v1/chat/completions")
            .bearer_auth(key)
            .header("content-type", "application/json")
            .timeout(Duration::from_secs(timeout_sec))
            .json(&body)
            .send();

        tokio::select! {
            _ = cancel_rx.changed() => {
                Err(("cancelled".to_string(), "キャンセルされました".to_string()))
            }
            res = req_fut => {
                let resp = res.map_err(|e| {
                    if e.is_timeout() {
                        ("timedOut".to_string(), "OpenAI API タイムアウト".to_string())
                    } else {
                        ("failed".to_string(), format!("OpenAI API 接続エラー: {}", e))
                    }
                })?;
                if !resp.status().is_success() {
                    return Err(("failed".to_string(), format!("OpenAI API HTTP {}", resp.status())));
                }
                let v: serde_json::Value = resp.json().await.map_err(|e| ("failed".to_string(), e.to_string()))?;
                let raw = v["choices"][0]["message"]["content"].as_str().unwrap_or("");
                let norm = normalize_llm_output(raw, max_chars);
                if norm.is_empty() {
                    return Err(("failed".to_string(), "OpenAI API から空の応答".to_string()));
                }
                Ok((norm, "openai-api".to_string()))
            }
        }
    }

    /// オフライン・タイムアウト時の日本語ローカルスマート要約フォールバック
    pub fn local_japanese_fallback(raw_text: &str, max_chars: i32) -> String {
        let re_space = Regex::new(r"\s+").unwrap();
        let mut text = re_space.replace_all(raw_text, " ").trim().to_string();
        if text.is_empty() {
            return "メモ".to_string();
        }

        let re_filler = Regex::new(
            r"(?:えーっと|えっと|えーと|えー+|あのー+|あの|うーん|まあ|まぁ|なんか|やっぱり|やっぱ|基本的に|正直|ぶっちゃけ|ちなみに|要するに|いわゆる|というか|っていうか|それで|だから|なので|ですね|ですよね|なんですよね|みたいな|感じで)[、,\s]*",
        )
        .unwrap();
        text = re_filler.replace_all(&text, "").to_string();

        let re_lead = Regex::new(r"^[、,\s]+").unwrap();
        text = re_lead.replace(&text, "").trim().to_string();

        let endings = [
            "ということなんですよね",
            "という感じなんですよね",
            "かなと思っています",
            "だと思っています",
            "だと思います",
            "なんですよね",
            "んですよね",
            "なんですけど",
            "んですけど",
            "ていました",
            "しています",
            "しました",
            "でした",
            "です",
            "ます",
        ];
        text = text
            .trim_matches(|c| matches!(c, '。' | '、' | '！' | '!' | '？' | '?'))
            .to_string();
        let char_count = text.chars().count();
        for end in endings {
            let end_len = end.chars().count();
            if text.ends_with(end) && char_count >= end_len + 6 {
                let keep = char_count - end_len;
                text = text.chars().take(keep).collect();
                break;
            }
        }
        text = text
            .trim_matches(|c| matches!(c, '。' | '、' | '！' | '!' | '？' | '?' | ' '))
            .to_string();

        let limit = max_chars.clamp(12, 48) as usize;
        if text.chars().count() > limit {
            let clipped: String = text.chars().take(limit.saturating_sub(1)).collect();
            let trimmed = clipped.trim_end_matches(|c| {
                matches!(c, '、' | ',' | '・' | 'の' | 'は' | 'が' | 'を' | 'に' | 'で' | 'と')
            });
            text = format!("{}…", trimmed);
        }

        if text.is_empty() {
            raw_text.chars().take(limit).collect()
        } else {
            text
        }
    }
}

fn build_summary_prompt(
    cleaned_input: &str,
    min_chars: i32,
    max_chars: i32,
    style: &str,
    custom_instruction: &str,
    context_block: &str,
) -> String {
    let style_rule = match style {
        "sentence" => "話し言葉を整えた短い文にする（です・ます調にしない）",
        "question" => "聞き手が深掘りするときの問いの形にする（例：〜の理由は？）",
        _ => "体言止めの見出しにする",
    };
    let custom_trimmed: String = custom_instruction.trim().chars().take(200).collect();
    let custom_line = if custom_trimmed.is_empty() {
        String::new()
    } else {
        format!("\n- 追加の指示：{}", custom_trimmed)
    };

    format!(
        "以下の撮影中の文字起こし抜粋を、マインドマップのノード見出しとして{}〜{}文字の日本語1行に要約してください。\nルール：\n- 出力は要約1行のみ（前置き・解説・箇条書き・カギ括弧・引用符は一切つけない）\n- 具体的な数字や固有名詞・重要キーワードを残す\n- {}{}\n{}\n抜粋：\n{}",
        min_chars, max_chars, style_rule, custom_line, context_block, cleaned_input
    )
}

fn normalize_llm_output(raw: &str, max_chars: i32) -> String {
    let mut line = match raw
        .lines()
        .map(|l| l.trim())
        .find(|l| !l.is_empty())
    {
        Some(l) => l.to_string(),
        None => return String::new(),
    };

    while let Some(first) = line.chars().next() {
        if matches!(first, '-' | '*' | '•' | '・' | '「' | '『' | '"' | '\'' | '【') {
            line = line[first.len_utf8()..].trim().to_string();
        } else {
            break;
        }
    }
    while let Some(last) = line.chars().last() {
        if matches!(last, '」' | '』' | '"' | '\'' | '】' | '。') {
            line = line[..line.len() - last.len_utf8()].trim().to_string();
        } else {
            break;
        }
    }

    let hard_limit = (max_chars + 5) as usize;
    if line.chars().count() > hard_limit {
        let prefix: String = line.chars().take((max_chars + 2) as usize).collect();
        line = format!("{}…", prefix);
    }
    line
}
