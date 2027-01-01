// ScriptMap 永続設定スキーマ（v2 後方互換完全維持 + v3.0 拡張）

use crate::storage::{atomic_write, StorageBridge};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::fs;
use std::sync::{Arc, RwLock};

fn default_version() -> i32 { 2 }
fn default_true() -> bool { true }
fn default_false() -> bool { false }
fn default_theme_mode() -> String { "system".to_string() }
fn default_launch_action() -> String { "lastProject".to_string() }
fn default_script_pane_width() -> i32 { 224 }
fn default_transcript_pane_width() -> i32 { 284 }
fn default_inspector_pane_width() -> i32 { 272 }
fn default_workspace_mode() -> String { "prep".to_string() }
fn default_drop_mode() -> String { "raw".to_string() }
fn default_invert_modifier() -> String { "option".to_string() }
fn default_parent_target() -> String { "selected".to_string() }
fn default_blank_target() -> String { "currentOrRoot".to_string() }
fn default_summary_engine() -> String { "claude-sonnet".to_string() }
fn default_max_chars() -> i32 { 25 }
fn default_summary_style() -> String { "headline".to_string() }
fn default_timeout_sec() -> i32 { 15 }
fn default_vad_sensitivity() -> String { "standard".to_string() }
fn default_silence_sec() -> f64 { 0.7 }
fn default_max_chunk_sec() -> i32 { 8 }
fn default_filler_words() -> Vec<String> {
    vec![
        "えーっと",
        "えっとですね",
        "えーとですね",
        "えっと",
        "えーと",
        "えー",
        "あのー",
        "あのですね",
        "あの",
        "そのー",
        "うーん",
        "うんと",
        "んー",
        "あー",
        "まあ",
        "まぁ",
        "なんかその",
        "なんか",
    ]
    .into_iter()
    .map(String::from)
    .collect()
}
fn default_auto_follow_strictness() -> String { "standard".to_string() }
fn default_auto_follow_mode() -> String { "auto".to_string() }
fn default_auto_place_style() -> String { "compact".to_string() }
fn default_auto_place_granularity() -> String { "standard".to_string() }
fn default_whisper_model() -> String { "ggml-large-v3-turbo-q5_0.bin".to_string() }
fn default_recording_mode() -> String { "mic".to_string() }
fn default_self_speaker_name() -> String { "自分".to_string() }
fn default_diarize_sensitivity() -> String { "standard".to_string() }
fn default_wheel_mode() -> String { "xmind".to_string() }
fn default_blank_drag_action() -> String { "marquee".to_string() }
fn default_edge_style() -> String { "elbow".to_string() }
fn default_spacing() -> String { "standard".to_string() }
fn default_node_wrap_width() -> String { "normal".to_string() }
fn default_hover_menu_delay_ms() -> i32 { 1000 }
fn default_minimap_mode() -> String { "auto".to_string() }
fn default_note_display_mode() -> String { "icon".to_string() }
fn default_quote_lines() -> i32 { 2 }
fn default_prompter_open_in() -> String { "overlay".to_string() }
fn default_font_scale() -> f64 { 1.0 }
fn default_mirror() -> String { "none".to_string() }
fn default_spoken_items() -> String { "dim".to_string() }
fn default_timer_mode() -> String { "elapsed".to_string() }
fn default_prompter_layout() -> String { "twoColumns".to_string() }
fn default_prompter_color_theme() -> String { "studio-dark".to_string() }
fn default_prompter_brightness() -> i32 { 100 }
fn default_shortcut_preset() -> String { "standard".to_string() }
fn default_ai_agent_engine() -> String { "auto".to_string() }
fn default_ai_claude_model() -> String { "sonnet".to_string() }
fn default_ai_claude_effort() -> String { "medium".to_string() }
fn default_ai_codex_model() -> String { "cli-default".to_string() }
fn default_ai_codex_effort() -> String { "cli-default".to_string() }
fn default_template_id() -> String { "blank".to_string() }
fn default_url_fetch_permission() -> String { "ask".to_string() }
fn default_active_output_profile_id() -> String { "standard".to_string() }

/// 新規プロジェクト作成用テンプレート定義（標準3種＋カスタム追加可能）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectTemplate {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub default_title: String,
    #[serde(default)]
    pub markdown: String,
    #[serde(default)]
    pub built_in: bool,
}

pub fn default_project_templates() -> Vec<ProjectTemplate> {
    vec![
        ProjectTemplate {
            id: "blank".to_string(),
            name: "空白（テーマのみ）".to_string(),
            description: "中心テーマのノード1つだけのシンプルな状態から開始".to_string(),
            default_title: "無題のマップ".to_string(),
            markdown: String::new(),
            built_in: true,
        },
        ProjectTemplate {
            id: "meeting".to_string(),
            name: "ミーティング・打ち合わせ".to_string(),
            description: "ゴール・進行役／参加者・アジェンダ・決定事項・ネクストアクション".to_string(),
            default_title: "ミーティング".to_string(),
            markdown: [
                "- 目的・今日のゴール",
                "  - 今日決めたいこと",
                "- 進行・参加メンバー",
                "  - 進行役：",
                "  - 参加者：",
                "  - 時間配分：",
                "- アジェンダ（議題）",
                "  - 議題 1：",
                "  - 議題 2：",
                "  - 質疑・懸念点の確認",
                "- 決定事項",
                "- ネクストアクション",
                "  - 担当・期限：",
            ]
            .join("\n"),
            built_in: true,
        },
        ProjectTemplate {
            id: "shooting".to_string(),
            name: "動画撮影・収録".to_string(),
            description: "オープニング・本編トピック・まとめ告知・収録前チェック".to_string(),
            default_title: "新規収録台本".to_string(),
            markdown: [
                "- オープニング・導入",
                "  - 結論・冒頭フック（15秒）",
                "  - 今日のテーマと流れ",
                "- 本編トピック 1",
                "  - 要点・具体例",
                "- 本編トピック 2",
                "  - 要点・具体例",
                "- まとめ・告知",
                "  - 視聴者へのメッセージ・告知",
                "- [追加] 収録前チェック・補足確認",
            ]
            .join("\n"),
            built_in: true,
        },
    ]
}

/// マインドマップ出力スタイル制御プロンプト（標準5種＋ユーザー独自追加・編集可能）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AiOutputProfile {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub prompt: String,
    #[serde(default)]
    pub built_in: bool,
}

/// 旧 v3.0.3〜v3.0.4 標準プロファイルの識別定数（既存 prefs.json の自動マイグレーション判定用）
const LEGACY_STANDARD_PROFILE_NAME: &str = "標準（構成 ＋ 要点メモ）";
const LEGACY_STANDARD_PROFILE_PROMPT: &str = "大見出しとサブトピックの2〜3階層に整理し、各ノードの下側メモ（note）に重要なポイント・具体的な数字・具体例を1〜3行で簡潔にまとめてください。";

pub fn default_standard_output_profile() -> AiOutputProfile {
    AiOutputProfile {
        id: "standard".to_string(),
        name: "標準（ツリー階層で展開）".to_string(),
        description: "理由・内訳・具体例も下段メモに隠さず、子ノード・孫ノードのツリーとして見やすく展開".to_string(),
        prompt: "理由・背景・内訳・具体例・数値・確認事項などの具体的な中身は、下段の補足メモ（note）に詰め込まず、必ず子ノード・孫ノード・ひ孫ノード（3〜5階層のツリー構造）として枝分かれさせて配置してください。各ノードは一目で読める明快な1文または端的なフレーズ（目安12〜32文字程度、1ノード1要素）に分け、原則として note は空文字列 \"\" にしてください（下段メモ欄は文字起こし要約の原文控え専用とします）。".to_string(),
        built_in: true,
    }
}

pub fn default_heading_with_notes_profile() -> AiOutputProfile {
    AiOutputProfile {
        id: "heading-with-notes".to_string(),
        name: "見出し ＋ 下段メモ".to_string(),
        description: "大見出し・サブトピックに分け、下側メモに要点・数字・具体例を簡潔に入れる".to_string(),
        prompt: LEGACY_STANDARD_PROFILE_PROMPT.to_string(),
        built_in: true,
    }
}

pub fn default_ai_output_profiles() -> Vec<AiOutputProfile> {
    vec![
        AiOutputProfile {
            id: "outline-only".to_string(),
            name: "概要のみ（シンプル見出し）".to_string(),
            description: "細かい本文は入れず、2〜3階層の簡潔な見出しノードだけで全体像を整理".to_string(),
            prompt: "細かい本文・セリフ・補足メモ（note）は原則入れず、2〜3階層の簡潔で視認性の高い見出しノードだけで全体像を構造化してください。各ノードの見出しは20字以内を目安に体言止め中心で端的にまとめ、note は空にしてください。".to_string(),
            built_in: true,
        },
        AiOutputProfile {
            id: "outline-with-opener".to_string(),
            name: "概要 ＋ 話し始めフレーズ".to_string(),
            description: "見出し階層を作り、各ノードの下側メモに具体的な話し始めの第一声と要点を入れる".to_string(),
            prompt: "2〜3階層の見出しノードで全体構成を作り、各主要ノードの下側メモ（note）に「話し始め：『〜』」の形式でそのまま口に出せる具体的な第一声（喋り出しフレーズ）と、続けて伝える要点1〜2行を簡潔に入れてください。".to_string(),
            built_in: true,
        },
        default_standard_output_profile(),
        default_heading_with_notes_profile(),
        AiOutputProfile {
            id: "detailed-script".to_string(),
            name: "詳細台本（セリフ・演出・確認事項）".to_string(),
            description: "つかみ・本編・締めの詳細トーク案・演出メモ・要確認事項まで展開".to_string(),
            prompt: "導入（つかみ）・本編・まとめまで階層展開し、各ノードの下側メモ（note）に具体的なトークセリフ案・間の取り方やテロップ等の演出メモを詳しく記載してください。事前確認すべき事項や深掘り候補も、別のノードとして配置してください。".to_string(),
            built_in: true,
        },
        AiOutputProfile {
            id: "meeting-agenda".to_string(),
            name: "ミーティング論点・アジェンダ整理".to_string(),
            description: "共有資料から会議のゴール・背景前提・議題・決めるべき論点のマップを作成".to_string(),
            prompt: "共有資料や指示内容から、ミーティング進行にすぐ使えるマインドマップを作成してください。第1階層を「目的・今日のゴール」「背景・前提情報」「議論すべきアジェンダ」「決めるべき論点・確認事項」「ネクストアクション候補」の軸で整理し、各ノードの下側メモ（note）に資料の根拠・数字・論点メモを簡潔に記載してください。".to_string(),
            built_in: true,
        },
    ]
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ScriptMapPrefs {
    #[serde(default = "default_version")]
    pub version: i32,
    #[serde(default)]
    pub general: GeneralPrefs,
    #[serde(default)]
    pub drop: DropPrefs,
    #[serde(default)]
    pub summary: SummaryPrefs,
    #[serde(default)]
    pub ai: AiPrefs,
    #[serde(default)]
    pub transcription: TranscriptionPrefs,
    #[serde(default)]
    pub canvas: CanvasPrefs,
    #[serde(default)]
    pub prompter: PrompterPrefs,
    #[serde(default)]
    pub recording: RecordingPrefs,
    #[serde(default)]
    pub shortcuts: ShortcutsPrefs,
}

impl Default for ScriptMapPrefs {
    fn default() -> Self {
        Self {
            version: 2,
            general: GeneralPrefs::default(),
            drop: DropPrefs::default(),
            summary: SummaryPrefs::default(),
            ai: AiPrefs::default(),
            transcription: TranscriptionPrefs::default(),
            canvas: CanvasPrefs::default(),
            prompter: PrompterPrefs::default(),
            recording: RecordingPrefs::default(),
            shortcuts: ShortcutsPrefs::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct GeneralPrefs {
    #[serde(default = "default_theme_mode")]
    pub theme_mode: String,
    #[serde(default = "default_launch_action")]
    pub launch_action: String,
    #[serde(default = "default_true")]
    pub show_script_sidebar: bool,
    #[serde(default = "default_true")]
    pub show_transcript_pane: bool,
    #[serde(default = "default_false")]
    pub show_inspector: bool,
    /// 右のペインの開け閉め（会議と撮影で別々に覚える）
    #[serde(default = "default_true")]
    pub inspector_in_meeting: bool,
    #[serde(default)]
    pub inspector_in_shoot: bool,
    #[serde(default = "default_script_pane_width")]
    pub script_pane_width: i32,
    #[serde(default = "default_transcript_pane_width")]
    pub transcript_pane_width: i32,
    #[serde(default = "default_inspector_pane_width")]
    pub inspector_pane_width: i32,
    #[serde(default = "default_workspace_mode")]
    pub workspace_mode: String,
    #[serde(default = "default_true")]
    pub restore_viewport: bool,
    #[serde(default = "default_false")]
    pub confirm_delete_with_children: bool,
    #[serde(default = "default_true")]
    pub daily_backup: bool,
    /// デバッグモード（デモ再生などのテスト用ボタンを表示：既定 false）
    #[serde(default = "default_false")]
    pub debug_mode: bool,
    /// 新規作成・初回起動・全削除時の既定テンプレート ID（既定 "blank"＝中心ノード1つのみ）
    #[serde(default = "default_template_id")]
    pub default_template_id: String,
    /// 新規プロジェクト用テンプレート一覧（標準3種＋カスタム追加可能）
    #[serde(default = "default_project_templates")]
    pub project_templates: Vec<ProjectTemplate>,
}

impl Default for GeneralPrefs {
    fn default() -> Self {
        Self {
            theme_mode: default_theme_mode(),
            launch_action: default_launch_action(),
            show_script_sidebar: true,
            show_transcript_pane: true,
            show_inspector: false,
            inspector_in_meeting: true,
            inspector_in_shoot: false,
            script_pane_width: 224,
            transcript_pane_width: 284,
            inspector_pane_width: 272,
            workspace_mode: default_workspace_mode(),
            restore_viewport: true,
            confirm_delete_with_children: false,
            daily_backup: true,
            debug_mode: false,
            default_template_id: default_template_id(),
            project_templates: default_project_templates(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DropPrefs {
    #[serde(default = "default_true")]
    pub ai_enabled: bool,
    #[serde(default = "default_drop_mode")]
    pub default_mode: String,
    #[serde(default = "default_invert_modifier")]
    pub invert_modifier: String,
    #[serde(default = "default_true")]
    pub show_toolbar_toggle: bool,
    #[serde(default = "default_parent_target")]
    pub parent_target: String,
    #[serde(default = "default_blank_target")]
    pub blank_target: String,
    #[serde(default = "default_true")]
    pub keep_raw_quote: bool,
}

impl Default for DropPrefs {
    fn default() -> Self {
        Self {
            ai_enabled: true,
            default_mode: default_drop_mode(),
            invert_modifier: default_invert_modifier(),
            show_toolbar_toggle: true,
            parent_target: default_parent_target(),
            blank_target: default_blank_target(),
            keep_raw_quote: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SummaryPrefs {
    /// "claude-sonnet" | "claude-haiku" | "anthropic-api" | "openai-api" | "local"
    #[serde(default = "default_summary_engine")]
    pub engine: String,
    #[serde(default = "default_max_chars")]
    pub max_chars: i32,
    #[serde(default = "default_summary_style")]
    pub style: String,
    #[serde(default)]
    pub custom_instruction: String,
    #[serde(default = "default_timeout_sec")]
    pub timeout_sec: i32,
    #[serde(default = "default_true")]
    pub fallback_to_local: bool,
    /// HTTP API 直接呼び出し用キー（任意：Windows 等の Claude CLI 未導入環境向け）
    #[serde(default)]
    pub anthropic_api_key: String,
    #[serde(default)]
    pub openai_api_key: String,
    #[serde(default)]
    pub api_model: String,
}

impl Default for SummaryPrefs {
    fn default() -> Self {
        Self {
            engine: default_summary_engine(),
            max_chars: 25,
            style: default_summary_style(),
            custom_instruction: String::new(),
            timeout_sec: 15,
            fallback_to_local: true,
            anthropic_api_key: String::new(),
            openai_api_key: String::new(),
            api_model: String::new(),
        }
    }
}

impl SummaryPrefs {
    pub fn min_chars(&self) -> i32 {
        if self.max_chars <= 15 {
            10
        } else if self.max_chars >= 35 {
            22
        } else {
            15
        }
    }
}

/// 右サイド AI 操作ハーネス設定（ローカル CLI 自動検出＋API フォールバック＋モデル・思考レベル＋URL 読込許可・出力スタイルプロンプト）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AiPrefs {
    /// "auto" | "claude-cli" | "codex-cli" | "anthropic-api" | "openai-api" | "gemini-api"
    #[serde(default = "default_ai_agent_engine")]
    pub agent_engine: String,
    /// Claude CLI 使用モデル（"sonnet" | "opus" | "haiku" | "fable" | "cli-default" | カスタムモデル名）
    #[serde(default = "default_ai_claude_model")]
    pub claude_model: String,
    /// Claude CLI 思考レベル（"cli-default" | "low" | "medium" | "high" | "xhigh" | "max"）
    #[serde(default = "default_ai_claude_effort")]
    pub claude_effort: String,
    /// Codex CLI 使用モデル（"cli-default" | カスタムモデル名）
    #[serde(default = "default_ai_codex_model")]
    pub codex_model: String,
    /// Codex CLI 思考レベル（"cli-default" | "low" | "medium" | "high" | "xhigh"）
    #[serde(default = "default_ai_codex_effort")]
    pub codex_effort: String,
    /// Anthropic API モデル名（空欄時は summary.api_model または既定モデル）
    #[serde(default)]
    pub anthropic_model: String,
    /// OpenAI API モデル名（空欄時は summary.api_model または既定モデル）
    #[serde(default)]
    pub openai_model: String,
    /// Google Gemini API キー（任意）
    #[serde(default)]
    pub gemini_api_key: String,
    /// Gemini モデル名（空欄時は既定モデル）
    #[serde(default)]
    pub gemini_model: String,
    /// URL 読み込みの許可スコープ既定: "ask"（毎回確認・既定） | "allow_all"（すべてのプロジェクトで常に許可）
    #[serde(default = "default_url_fetch_permission")]
    pub url_fetch_permission: String,
    /// マインドマップ出力スタイル制御プロンプト一覧
    #[serde(default = "default_ai_output_profiles")]
    pub output_profiles: Vec<AiOutputProfile>,
    /// 現在選択中の出力スタイル ID（既定 "standard"）
    #[serde(default = "default_active_output_profile_id")]
    pub active_output_profile_id: String,
    /// すべての出力スタイルへ共通追加するユーザー独自ルール（任意）
    #[serde(default)]
    pub custom_global_rule: String,
}

impl Default for AiPrefs {
    fn default() -> Self {
        Self {
            agent_engine: default_ai_agent_engine(),
            claude_model: default_ai_claude_model(),
            claude_effort: default_ai_claude_effort(),
            codex_model: default_ai_codex_model(),
            codex_effort: default_ai_codex_effort(),
            anthropic_model: String::new(),
            openai_model: String::new(),
            gemini_api_key: String::new(),
            gemini_model: String::new(),
            url_fetch_permission: default_url_fetch_permission(),
            output_profiles: default_ai_output_profiles(),
            active_output_profile_id: default_active_output_profile_id(),
            custom_global_rule: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptionPrefs {
    #[serde(default)]
    pub input_device_uid: Option<String>,
    #[serde(default = "default_vad_sensitivity")]
    pub vad_sensitivity: String,
    #[serde(default = "default_silence_sec")]
    pub silence_sec: f64,
    #[serde(default = "default_max_chunk_sec")]
    pub max_chunk_sec: i32,
    #[serde(default = "default_true")]
    pub remove_fillers: bool,
    #[serde(default = "default_filler_words")]
    pub filler_words: Vec<String>,
    #[serde(default = "default_true")]
    pub auto_follow: bool,
    #[serde(default = "default_auto_follow_strictness")]
    pub auto_follow_strictness: String,
    #[serde(default = "default_auto_follow_mode")]
    pub auto_follow_mode: String,
    /// 自動追従マッチ時に既存の台本メモ下へ発話要約を追記するか（既定 false：既存メモを保持し発話リンクのみ紐づけ）
    #[serde(default = "default_false")]
    pub auto_follow_append_spoken_note: bool,
    /// 録音中の文字起こしをリアルタイムでマインドマップの新規枝として自動配置するか（既定 false）
    #[serde(default = "default_false")]
    pub auto_place_on_map: bool,
    /// リアルタイム自動マップ配置の見出しスタイル（後方互換フィールド）
    #[serde(default = "default_auto_place_style")]
    pub auto_place_style: String,
    /// AI 自動マップ構造化の整理粒度: "standard"（既定：論点ごとに構造化） | "coarse"（大枠のみ：話題のまとまり単位）
    #[serde(default = "default_auto_place_granularity")]
    pub auto_place_granularity: String,
    /// 確定した発話を録音しながら AI で整える（文をつなぐ・句読点・誤字。既定 false）
    #[serde(default = "default_false")]
    pub tidy_transcript: bool,
    #[serde(default = "default_true")]
    pub unload_model_on_stop: bool,
    /// 使用する GGML Whisper モデルファイル名
    #[serde(default = "default_whisper_model")]
    pub whisper_model: String,
    /// 収録モード: "mic"（マイクのみ） | "meeting"（MTG分離：自分マイク＋相手PC音）
    #[serde(default = "default_recording_mode")]
    pub recording_mode: String,
    /// 自分チャンネルの話者名（既定「自分」）
    #[serde(default = "default_self_speaker_name")]
    pub self_speaker_name: String,
    /// 相手音声・対面収録での声紋クラスタリング話者分離 ON/OFF（既定 true）
    #[serde(default = "default_true")]
    pub diarize_speakers: bool,
    /// 声紋クラスタリング感度: "high" | "standard" | "low"
    #[serde(default = "default_diarize_sensitivity")]
    pub diarize_sensitivity: String,
}

impl Default for TranscriptionPrefs {
    fn default() -> Self {
        Self {
            input_device_uid: None,
            vad_sensitivity: default_vad_sensitivity(),
            silence_sec: 0.7,
            max_chunk_sec: 8,
            remove_fillers: true,
            filler_words: default_filler_words(),
            auto_follow: true,
            auto_follow_strictness: default_auto_follow_strictness(),
            auto_follow_mode: default_auto_follow_mode(),
            auto_follow_append_spoken_note: false,
            auto_place_on_map: false,
            auto_place_style: default_auto_place_style(),
            auto_place_granularity: default_auto_place_granularity(),
            tidy_transcript: false,
            unload_model_on_stop: true,
            whisper_model: default_whisper_model(),
            recording_mode: default_recording_mode(),
            self_speaker_name: default_self_speaker_name(),
            diarize_speakers: true,
            diarize_sensitivity: default_diarize_sensitivity(),
        }
    }
}

impl TranscriptionPrefs {
    pub fn rms_threshold(&self) -> f32 {
        match self.vad_sensitivity.as_str() {
            "high" => 0.006,
            "low" => 0.018,
            _ => 0.010,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CanvasPrefs {
    #[serde(default = "default_wheel_mode")]
    pub wheel_mode: String,
    #[serde(default = "default_blank_drag_action")]
    pub blank_drag_action: String,
    #[serde(default = "default_edge_style")]
    pub edge_style: String,
    #[serde(default = "default_spacing")]
    pub spacing: String,
    #[serde(default = "default_node_wrap_width")]
    pub node_wrap_width: String,
    #[serde(default = "default_true")]
    pub align_sibling_widths: bool,
    #[serde(default = "default_hover_menu_delay_ms")]
    pub hover_menu_delay_ms: i32,
    #[serde(default = "default_minimap_mode")]
    pub minimap_mode: String,
    #[serde(default = "default_false")]
    pub show_grid: bool,
    #[serde(default = "default_note_display_mode")]
    pub note_display_mode: String,
    #[serde(default = "default_quote_lines")]
    pub quote_lines: i32,
    #[serde(default = "default_false")]
    pub animate_navigation: bool,
    #[serde(default = "default_true")]
    pub auto_layout_on_edit: bool,
    #[serde(default = "default_false")]
    pub xmind_style_v214_applied: bool,
}

impl Default for CanvasPrefs {
    fn default() -> Self {
        Self {
            wheel_mode: default_wheel_mode(),
            blank_drag_action: default_blank_drag_action(),
            edge_style: default_edge_style(),
            spacing: default_spacing(),
            node_wrap_width: default_node_wrap_width(),
            align_sibling_widths: true,
            hover_menu_delay_ms: 1000,
            minimap_mode: default_minimap_mode(),
            show_grid: false,
            note_display_mode: default_note_display_mode(),
            quote_lines: 2,
            animate_navigation: false,
            auto_layout_on_edit: true,
            xmind_style_v214_applied: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PrompterPrefs {
    #[serde(default = "default_prompter_open_in")]
    pub open_in: String,
    #[serde(default)]
    pub screen_id: Option<String>,
    #[serde(default = "default_font_scale")]
    pub font_scale: f64,
    #[serde(default = "default_mirror")]
    pub mirror: String,
    #[serde(default = "default_spoken_items")]
    pub spoken_items: String,
    #[serde(default = "default_true")]
    pub show_details: bool,
    #[serde(default = "default_true")]
    pub show_timer: bool,
    #[serde(default = "default_timer_mode")]
    pub timer_mode: String,
    #[serde(default)]
    pub target_duration_min: i32,
    #[serde(default)]
    pub cue_banner_sec: i32,
    #[serde(default = "default_prompter_layout")]
    pub layout: String,
    #[serde(default = "default_false")]
    pub always_on_top: bool,
    #[serde(default = "default_prompter_color_theme")]
    pub color_theme: String,
    #[serde(default = "default_prompter_brightness")]
    pub brightness: i32,
}

impl Default for PrompterPrefs {
    fn default() -> Self {
        Self {
            open_in: default_prompter_open_in(),
            screen_id: None,
            font_scale: 1.0,
            mirror: default_mirror(),
            spoken_items: default_spoken_items(),
            show_details: true,
            show_timer: true,
            timer_mode: default_timer_mode(),
            target_duration_min: 0,
            cue_banner_sec: 0,
            layout: default_prompter_layout(),
            always_on_top: false,
            color_theme: default_prompter_color_theme(),
            brightness: default_prompter_brightness(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RecordingPrefs {
    #[serde(default = "default_true")]
    pub confirm_stop: bool,
    #[serde(default = "default_false")]
    pub open_prompter_on_record: bool,
}

impl Default for RecordingPrefs {
    fn default() -> Self {
        Self {
            confirm_stop: true,
            open_prompter_on_record: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ShortcutsPrefs {
    #[serde(default = "default_shortcut_preset")]
    pub preset: String,
    #[serde(default)]
    pub overrides: BTreeMap<String, String>,
}

impl Default for ShortcutsPrefs {
    fn default() -> Self {
        Self {
            preset: default_shortcut_preset(),
            overrides: BTreeMap::new(),
        }
    }
}

impl ScriptMapPrefs {
    /// 値域クランプと v2.1.4 マイグレーションの適用
    pub fn sanitize(&mut self) {
        self.general.script_pane_width = self.general.script_pane_width.clamp(170, 400);
        self.general.transcript_pane_width = self.general.transcript_pane_width.clamp(220, 520);
        self.general.inspector_pane_width = self.general.inspector_pane_width.clamp(220, 440);
        self.general.workspace_mode = if self.general.workspace_mode == "record" {
            "record".to_string()
        } else {
            "prep".to_string()
        };
        if self.general.project_templates.is_empty() {
            self.general.project_templates = default_project_templates();
        }
        // 標準テンプレート ID（blank / meeting / shooting）が欠けていれば先頭に補完しつつカスタムを保持
        for tpl in &mut self.general.project_templates {
            tpl.id = tpl.id.trim().chars().take(64).collect();
            tpl.name = tpl.name.trim().chars().take(80).collect();
            tpl.description = tpl.description.trim().chars().take(180).collect();
            tpl.default_title = tpl.default_title.trim().chars().take(80).collect();
            tpl.markdown = tpl.markdown.chars().take(16_000).collect();
        }
        self.general.project_templates.retain(|t| !t.id.is_empty() && !t.name.is_empty());
        if self.general.project_templates.is_empty() {
            self.general.project_templates = default_project_templates();
        }
        if !self
            .general
            .project_templates
            .iter()
            .any(|t| t.id == self.general.default_template_id)
        {
            self.general.default_template_id = self
                .general
                .project_templates
                .first()
                .map(|t| t.id.clone())
                .unwrap_or_else(default_template_id);
        }

        self.drop.default_mode = match self.drop.default_mode.as_str() {
            "summary" | "summarize" => "summary".to_string(),
            _ => "raw".to_string(),
        };
        self.drop.blank_target = if self.drop.blank_target == "floating" {
            "floating".to_string()
        } else {
            "currentOrRoot".to_string()
        };

        self.summary.max_chars = self.summary.max_chars.clamp(15, 45);
        self.summary.timeout_sec = self.summary.timeout_sec.clamp(10, 40);

        // 旧バージョンの "local" を含め、実 AI エンジン以外はすべて "auto" へ自動マイグレーション
        if !matches!(
            self.ai.agent_engine.as_str(),
            "auto"
                | "claude-cli"
                | "codex-cli"
                | "anthropic-api"
                | "openai-api"
                | "gemini-api"
        ) {
            self.ai.agent_engine = default_ai_agent_engine();
        }
        let sanitize_model = |raw: &str, fallback: &str| -> String {
            let cleaned: String = raw
                .trim()
                .chars()
                .filter(|c| !c.is_control())
                .take(120)
                .collect();
            if cleaned.is_empty() || cleaned.starts_with('-') {
                fallback.to_string()
            } else {
                cleaned
            }
        };
        self.ai.claude_model = sanitize_model(&self.ai.claude_model, "sonnet");
        let claude_eff = self.ai.claude_effort.trim().to_ascii_lowercase();
        self.ai.claude_effort = if matches!(
            claude_eff.as_str(),
            "cli-default" | "low" | "medium" | "high" | "xhigh" | "max"
        ) {
            claude_eff
        } else {
            default_ai_claude_effort()
        };
        self.ai.codex_model = sanitize_model(&self.ai.codex_model, "cli-default");
        let codex_eff = self.ai.codex_effort.trim().to_ascii_lowercase();
        self.ai.codex_effort = if matches!(
            codex_eff.as_str(),
            "cli-default" | "low" | "medium" | "high" | "xhigh"
        ) {
            codex_eff
        } else {
            default_ai_codex_effort()
        };
        self.ai.anthropic_model = sanitize_model(&self.ai.anthropic_model, "");
        self.ai.openai_model = sanitize_model(&self.ai.openai_model, "");
        self.ai.gemini_model = sanitize_model(&self.ai.gemini_model, "");
        self.ai.url_fetch_permission = if self.ai.url_fetch_permission == "allow_all" {
            "allow_all".to_string()
        } else {
            "ask".to_string()
        };
        if self.ai.output_profiles.is_empty() {
            self.ai.output_profiles = default_ai_output_profiles();
        }
        for prof in &mut self.ai.output_profiles {
            prof.id = prof.id.trim().chars().take(64).collect();
            prof.name = prof.name.trim().chars().take(80).collect();
            prof.description = prof.description.trim().chars().take(180).collect();
            prof.prompt = prof.prompt.trim().chars().take(4000).collect();
        }
        self.ai.output_profiles.retain(|p| !p.id.is_empty() && !p.name.is_empty());
        if self.ai.output_profiles.is_empty() {
            self.ai.output_profiles = default_ai_output_profiles();
        }
        // v3.0.5 マイグレーション：旧 built-in の "standard" がユーザー未編集のまま保存されていれば新ツリー展開スタイルへ自動更新
        let mut standard_idx: Option<usize> = None;
        for (idx, prof) in self.ai.output_profiles.iter_mut().enumerate() {
            if prof.id == "standard" {
                standard_idx = Some(idx);
                let is_legacy_unmodified = (prof.name == LEGACY_STANDARD_PROFILE_NAME
                    && prof.prompt == LEGACY_STANDARD_PROFILE_PROMPT)
                    || (prof.name == LEGACY_STANDARD_PROFILE_NAME && prof.prompt.is_empty());
                if is_legacy_unmodified {
                    *prof = default_standard_output_profile();
                }
            }
        }
        // v3.3.0：状態を「まだ」「済」の2つにしたので、付属の文にある前の状態の書き方だけを直す
        for prof in self.ai.output_profiles.iter_mut().filter(|p| p.built_in) {
            prof.prompt = prof
                .prompt
                .replace(
                    "事前確認すべき事項や深掘り候補は status を \"extra\"（追加で話す）ノードとして配置してください。",
                    "事前確認すべき事項や深掘り候補も、別のノードとして配置してください。",
                )
                .replace("確認事項（status: extra）", "確認事項");
        }
        // 旧方式（見出し＋下段メモ）を別プリセットとして利用できるよう欠けていれば補完
        if !self.ai.output_profiles.iter().any(|p| p.id == "heading-with-notes") {
            let insert_at = standard_idx
                .map(|i| (i + 1).min(self.ai.output_profiles.len()))
                .unwrap_or(self.ai.output_profiles.len());
            self.ai
                .output_profiles
                .insert(insert_at, default_heading_with_notes_profile());
        }
        if !self
            .ai
            .output_profiles
            .iter()
            .any(|p| p.id == self.ai.active_output_profile_id)
        {
            self.ai.active_output_profile_id = self
                .ai
                .output_profiles
                .iter()
                .find(|p| p.id == "standard")
                .or_else(|| self.ai.output_profiles.first())
                .map(|p| p.id.clone())
                .unwrap_or_else(default_active_output_profile_id);
        }
        self.ai.custom_global_rule = self.ai.custom_global_rule.trim().chars().take(2000).collect();

        self.transcription.silence_sec = self.transcription.silence_sec.clamp(0.4, 1.5);
        self.transcription.max_chunk_sec = self.transcription.max_chunk_sec.clamp(5, 15);
        if self.transcription.whisper_model.trim().is_empty() {
            self.transcription.whisper_model = default_whisper_model();
        }
        self.transcription.recording_mode = if self.transcription.recording_mode == "meeting" {
            "meeting".to_string()
        } else {
            "mic".to_string()
        };
        if self.transcription.self_speaker_name.trim().is_empty() {
            self.transcription.self_speaker_name = default_self_speaker_name();
        }
        if !matches!(
            self.transcription.diarize_sensitivity.as_str(),
            "high" | "standard" | "low"
        ) {
            self.transcription.diarize_sensitivity = default_diarize_sensitivity();
        }
        if !matches!(
            self.transcription.auto_place_style.as_str(),
            "compact" | "raw" | "ai"
        ) {
            self.transcription.auto_place_style = default_auto_place_style();
        }
        if !matches!(
            self.transcription.auto_place_granularity.as_str(),
            "standard" | "coarse"
        ) {
            self.transcription.auto_place_granularity = default_auto_place_granularity();
        }

        self.canvas.blank_drag_action = if self.canvas.blank_drag_action == "pan" {
            "pan".to_string()
        } else {
            "marquee".to_string()
        };
        if !matches!(
            self.canvas.node_wrap_width.as_str(),
            "compact" | "normal" | "wide"
        ) {
            self.canvas.node_wrap_width = "normal".to_string();
        }
        self.canvas.hover_menu_delay_ms = self.canvas.hover_menu_delay_ms.clamp(0, 3000);
        if !matches!(self.canvas.minimap_mode.as_str(), "auto" | "always" | "off") {
            self.canvas.minimap_mode = "auto".to_string();
        }
        if !self.canvas.xmind_style_v214_applied {
            self.canvas.edge_style = "elbow".to_string();
            self.canvas.show_grid = false;
            self.canvas.xmind_style_v214_applied = true;
        } else {
            self.canvas.edge_style = if self.canvas.edge_style == "curve" {
                "curve".to_string()
            } else {
                "elbow".to_string()
            };
        }
        if !matches!(
            self.canvas.note_display_mode.as_str(),
            "icon" | "1" | "2" | "4" | "full"
        ) {
            self.canvas.note_display_mode = "icon".to_string();
        }

        self.prompter.font_scale = self.prompter.font_scale.clamp(0.8, 2.5);
        self.prompter.target_duration_min = self.prompter.target_duration_min.clamp(0, 180);
        self.prompter.cue_banner_sec = self.prompter.cue_banner_sec.max(0);
        if !matches!(
            self.prompter.color_theme.as_str(),
            "studio-dark" | "studio-amber" | "studio-green"
        ) {
            self.prompter.color_theme = default_prompter_color_theme();
        }
        self.prompter.brightness = self.prompter.brightness.clamp(50, 100);
    }
}

#[derive(Clone)]
pub struct PrefsStore {
    storage: StorageBridge,
    prefs: Arc<RwLock<ScriptMapPrefs>>,
}

impl PrefsStore {
    pub fn new(storage: StorageBridge) -> Self {
        let loaded = Self::load_from_disk(&storage);
        Self {
            storage,
            prefs: Arc::new(RwLock::new(loaded)),
        }
    }

    pub fn get(&self) -> ScriptMapPrefs {
        self.prefs.read().unwrap().clone()
    }

    pub fn to_value(&self) -> Value {
        serde_json::to_value(self.get()).unwrap_or_else(|_| Value::Object(Map::new()))
    }

    pub fn reload_from_disk(&self) -> ScriptMapPrefs {
        let loaded = Self::load_from_disk(&self.storage);
        *self.prefs.write().unwrap() = loaded.clone();
        loaded
    }

    /// 部分パッチ JSON を深くマージし、即座にディスクへアトミック保存する
    pub fn merge_patch(&self, patch: &Value) -> Result<ScriptMapPrefs, String> {
        let mut base = self.to_value();
        deep_merge(&mut base, patch);
        let mut decoded: ScriptMapPrefs = serde_json::from_value(base)
            .map_err(|e| format!("設定のデコードに失敗しました: {}", e))?;
        decoded.sanitize();
        *self.prefs.write().unwrap() = decoded.clone();
        self.save_to_disk(&decoded)?;
        Ok(decoded)
    }

    pub fn reset_all(&self) -> Result<ScriptMapPrefs, String> {
        let mut fresh = ScriptMapPrefs::default();
        fresh.sanitize();
        *self.prefs.write().unwrap() = fresh.clone();
        self.save_to_disk(&fresh)?;
        Ok(fresh)
    }

    pub fn flush_save(&self) -> Result<(), String> {
        let current = self.get();
        self.save_to_disk(&current)
    }

    fn save_to_disk(&self, value: &ScriptMapPrefs) -> Result<(), String> {
        let path = self.storage.prefs_file();
        let pretty = serde_json::to_string_pretty(value)
            .map_err(|e| format!("prefs.json のシリアライズに失敗しました: {}", e))?;
        atomic_write(&path, pretty.as_bytes())
            .map_err(|e| format!("prefs.json の保存に失敗しました: {}", e))?;
        Ok(())
    }

    fn load_from_disk(storage: &StorageBridge) -> ScriptMapPrefs {
        let path = storage.prefs_file();
        if !path.exists() {
            return ScriptMapPrefs::default();
        }
        match fs::read_to_string(&path) {
            Ok(text) => match serde_json::from_str::<ScriptMapPrefs>(&text) {
                Ok(mut p) => {
                    p.sanitize();
                    p
                }
                Err(_) => ScriptMapPrefs::default(),
            },
            Err(_) => ScriptMapPrefs::default(),
        }
    }
}

fn deep_merge(base: &mut Value, patch: &Value) {
    if let (Value::Object(base_map), Value::Object(patch_map)) = (base, patch) {
        for (k, v) in patch_map {
            if v.is_null() {
                base_map.remove(k);
            } else if k == "overrides" && v.is_object() {
                // overrides はキー削除を反映できるよう丸ごと置換
                base_map.insert(k.clone(), v.clone());
            } else if let Some(existing) = base_map.get_mut(k) {
                if existing.is_object() && v.is_object() {
                    deep_merge(existing, v);
                } else {
                    *existing = v.clone();
                }
            } else {
                base_map.insert(k.clone(), v.clone());
            }
        }
    }
}
