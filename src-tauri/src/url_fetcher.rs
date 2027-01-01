// ScriptMap v3.0.3 — 5層セキュリティ防御付き URL コンテンツ抽出エンジン
// （Google ドキュメント / スプレッドシート / スライド / 一般 Web ページ対応）

use futures_util::future::join_all;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, ToSocketAddrs};
use std::sync::{OnceLock, RwLock};
use std::time::Duration;

/// 同時取得する URL 上限
pub const MAX_FETCH_URLS: usize = 3;
/// 1件あたりの抽出テキスト上限文字数
pub const MAX_EXTRACTED_CHARS: usize = 32_000;
/// 1リクエストあたりの HTTP タイムアウト秒数
const REQUEST_TIMEOUT_SEC: u64 = 15;
/// 1レスポンスあたりの最大読み込みバイト数（4 MB：巨大ペイロード爆弾防御）
const MAX_BODY_BYTES: usize = 4 * 1024 * 1024;

pub const AUTH_REQUIRED_MESSAGE: &str = "このページは非公開（ログイン必須）またはアクセス制限されています。Google ドキュメントの場合は右上の『共有 ＞ リンクを知っている全員（閲覧者）』に変更するか、本文をコピーして貼り付けてください。";
pub const BLOCKED_CHALLENGE_MESSAGE: &str = "このページはアクセス保護（ボット確認・CAPTCHA 等）のため自動取得を停止しました。ブラウザでページを開き、本文をコピーして貼り付けてください。";

/// 自動テスト（--selftest / --screenshot）の一時モック HTTP サーバー専用ローカルポート許可リスト
static ALLOWED_LOCAL_TEST_PORTS: OnceLock<RwLock<HashSet<u16>>> = OnceLock::new();

fn local_test_ports() -> &'static RwLock<HashSet<u16>> {
    ALLOWED_LOCAL_TEST_PORTS.get_or_init(|| RwLock::new(HashSet::new()))
}

/// プロセス内部テスト専用：一時モックサーバーの 127.0.0.1:<port> のみ許可リストへ登録
pub fn allow_local_test_port(port: u16) {
    if let Ok(mut set) = local_test_ports().write() {
        set.insert(port);
    }
}

/// プロセス内部テスト専用：一時モックサーバーのポート許可を解除
pub fn revoke_local_test_port(port: u16) {
    if let Ok(mut set) = local_test_ports().write() {
        set.remove(&port);
    }
}

fn is_allowed_local_test_target(host: &str, port: Option<u16>) -> bool {
    let Some(p) = port else {
        return false;
    };
    let h = host.to_ascii_lowercase();
    if h != "127.0.0.1" && h != "::1" && h != "[::1]" {
        return false;
    }
    local_test_ports()
        .read()
        .map(|set| set.contains(&p))
        .unwrap_or(false)
}

/// 危険な実行ファイル・アーカイブ拡張子リスト（通信前に即ブロック）
const DANGEROUS_EXTENSIONS: &[&str] = &[
    ".exe", ".msi", ".dmg", ".pkg", ".scr", ".bat", ".cmd", ".sh", ".vbs", ".jar", ".apk", ".iso",
    ".com", ".pif", ".ps1", ".deb", ".rpm", ".dll", ".so", ".dylib", ".msi", ".appimage",
];

/// 短縮 URL サービス一覧（最終遷移先ドメインが事前に見えないため要注意扱い）
const SHORTENER_HOSTS: &[&str] = &[
    "bit.ly",
    "tinyurl.com",
    "t.co",
    "is.gd",
    "goo.gl",
    "ow.ly",
    "buff.ly",
    "rebrand.ly",
    "shorturl.at",
    "rb.gy",
    "cutt.ly",
    "tiny.cc",
    "v.gd",
    "x.gd",
    "s.id",
    "00m.in",
    "amzn.to",
];

/// テキスト・文書系として読み取りを許可する Content-Type allowlist
const ALLOWED_CONTENT_TYPES: &[&str] = &[
    "text/html",
    "text/plain",
    "text/markdown",
    "text/x-markdown",
    "text/csv",
    "text/tab-separated-values",
    "text/xml",
    "application/xhtml+xml",
    "application/json",
    "application/xml",
    "application/rss+xml",
    "application/atom+xml",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UrlSafetyCheck {
    pub url: String,
    /// "safe" | "caution" | "blocked"
    pub risk_level: String,
    pub reasons: Vec<String>,
    pub host: String,
    pub is_google_workspace: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FetchedUrlItem {
    pub url: String,
    pub final_url: String,
    /// "google-docs" | "google-docs-pub" | "google-sheets" | "google-slides" | "web"
    pub source_type: String,
    /// "ok" | "auth_required" | "blocked_challenge" | "blocked_unsafe" | "blocked_binary" | "blocked_oversized" | "invalid_url" | "error"
    pub status: String,
    pub title: String,
    pub content: String,
    pub char_count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub security_note: Option<String>,
    #[serde(default)]
    pub injection_sanitized: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedFetchPlan {
    pub source_type: String,
    pub candidates: Vec<FetchCandidate>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchCandidate {
    pub url: String,
    /// "markdown" | "text" | "csv" | "html"
    pub expected_format: String,
}

/// IPv4 アドレスがローカル・プライベート・リンクローカル・メタデータ・予約帯域に該当するか判定（SSRF 防御）
pub fn is_blocked_ipv4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    ip.is_loopback()                                    // 127.0.0.0/8
        || ip.is_private()                              // 10/8, 172.16/12, 192.168/16
        || ip.is_link_local()                           // 169.254.0.0/16 (AWS/GCP メタデータ含む)
        || ip.is_unspecified()                          // 0.0.0.0
        || ip.is_broadcast()                            // 255.255.255.255
        || ip.is_multicast()                            // 224.0.0.0/4
        || ip.is_documentation()                        // 192.0.2/24, 198.51.100/24, 203.0.113/24
        || (o[0] == 100 && (o[1] & 0b1100_0000) == 64)  // 100.64.0.0/10 (CGNAT)
        || o[0] == 0                                    // 0.0.0.0/8
        || (o[0] == 192 && o[1] == 0 && o[2] == 0)      // 192.0.0.0/24
        || (o[0] == 198 && (o[1] == 18 || o[1] == 19))  // 198.18.0.0/15
        || o[0] >= 240                                  // 240.0.0.0/4 予約帯域
}

/// IPv6 アドレスがローカル・プライベート・リンクローカル・未指定・IPv4射影内部アドレスに該当するか判定
pub fn is_blocked_ipv6(ip: Ipv6Addr) -> bool {
    let segs = ip.segments();
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_blocked_ipv4(v4);
    }
    ip.is_loopback()                         // ::1
        || ip.is_unspecified()               // ::
        || ip.is_multicast()                 // ff00::/8
        || (segs[0] & 0xfe00) == 0xfc00      // fc00::/7 ユニークローカル
        || (segs[0] & 0xffc0) == 0xfe80      // fe80::/10 リンクローカル
        || (segs[0] & 0xffc0) == 0xfec0      // fec0::/10 サイトローカル
}

pub fn is_blocked_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_blocked_ipv4(v4),
        IpAddr::V6(v6) => is_blocked_ipv6(v6),
    }
}

fn is_blocked_local_hostname(host_lower: &str) -> bool {
    host_lower == "localhost"
        || host_lower.ends_with(".localhost")
        || host_lower.ends_with(".local")
        || host_lower.ends_with(".internal")
        || host_lower.ends_with(".home.arpa")
        || host_lower == "metadata.google.internal"
        || host_lower == "metadata"
}

fn is_shortener_host(host_lower: &str) -> bool {
    SHORTENER_HOSTS
        .iter()
        .any(|s| host_lower == *s || host_lower.ends_with(&format!(".{}", s)))
}

fn is_google_workspace_host(host_lower: &str) -> bool {
    host_lower == "docs.google.com"
        || host_lower == "drive.google.com"
        || host_lower == "sheets.google.com"
        || host_lower == "slides.google.com"
}

/// 第1層：URL 構文・フィッシング偽装・SSRF・危険拡張子・要注意サイト（HTTP / Punycode / 生IP / 短縮URL）の事前検証
pub fn validate_url_safety(raw_url: &str) -> UrlSafetyCheck {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() || trimmed.len() > 2048 {
        return UrlSafetyCheck {
            url: trimmed.to_string(),
            risk_level: "blocked".to_string(),
            reasons: vec!["URL の形式が無効または長すぎます。".to_string()],
            host: String::new(),
            is_google_workspace: false,
        };
    }

    let parsed = match reqwest::Url::parse(trimmed) {
        Ok(u) => u,
        Err(_) => {
            return UrlSafetyCheck {
                url: trimmed.to_string(),
                risk_level: "blocked".to_string(),
                reasons: vec!["有効な URL 形式として解析できませんでした。".to_string()],
                host: String::new(),
                is_google_workspace: false,
            };
        }
    };

    let scheme = parsed.scheme().to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return UrlSafetyCheck {
            url: trimmed.to_string(),
            risk_level: "blocked".to_string(),
            reasons: vec![format!(
                "許可されていないスキーム（{}://）のためブロックしました。http:// または https:// のみ読み込めます。",
                scheme
            )],
            host: String::new(),
            is_google_workspace: false,
        };
    }

    // 認証情報偽装 URL（@ トリック：https://docs.google.com@evil.example/...）の即ブロック
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return UrlSafetyCheck {
            url: trimmed.to_string(),
            risk_level: "blocked".to_string(),
            reasons: vec!["URL に認証情報（@ 記号による偽装の疑い）が含まれているためブロックしました。".to_string()],
            host: parsed.host_str().unwrap_or("").to_string(),
            is_google_workspace: false,
        };
    }

    let Some(host_raw) = parsed.host_str() else {
        return UrlSafetyCheck {
            url: trimmed.to_string(),
            risk_level: "blocked".to_string(),
            reasons: vec!["ホスト名が含まれていない URL のためブロックしました。".to_string()],
            host: String::new(),
            is_google_workspace: false,
        };
    };

    let host_lower = host_raw.to_ascii_lowercase();
    let host_unbracketed = host_lower.trim_start_matches('[').trim_end_matches(']');
    let port = parsed.port();
    let test_port_allowed = is_allowed_local_test_target(&host_lower, port);
    let is_gw = is_google_workspace_host(&host_lower);

    // ローカル・プライベート・クラウドメタデータ IP / ホストの即ブロック（SSRF 防御）
    if !test_port_allowed {
        if is_blocked_local_hostname(&host_lower) {
            return UrlSafetyCheck {
                url: trimmed.to_string(),
                risk_level: "blocked".to_string(),
                reasons: vec!["ローカルホストまたは内部ネットワーク向け URL のためブロックしました。".to_string()],
                host: host_raw.to_string(),
                is_google_workspace: false,
            };
        }
        if let Ok(ip) = host_unbracketed.parse::<IpAddr>() {
            if is_blocked_ip(ip) {
                return UrlSafetyCheck {
                    url: trimmed.to_string(),
                    risk_level: "blocked".to_string(),
                    reasons: vec!["プライベート IP・ループバック・クラウドメタデータ領域へのアクセスのためブロックしました。".to_string()],
                    host: host_raw.to_string(),
                    is_google_workspace: false,
                };
            }
        }
    }

    // 危険な実行ファイル・アーカイブ直リンクの即ブロック
    let path_lower = parsed.path().to_ascii_lowercase();
    if let Some(ext) = DANGEROUS_EXTENSIONS.iter().find(|e| path_lower.ends_with(*e)) {
        return UrlSafetyCheck {
            url: trimmed.to_string(),
            risk_level: "blocked".to_string(),
            reasons: vec![format!(
                "実行ファイル・インストーラ等の危険な拡張子（{}）への直リンクのためブロックしました。",
                ext
            )],
            host: host_raw.to_string(),
            is_google_workspace: false,
        };
    }

    // 要注意（Caution）判定：「すべてのプロジェクトで常に許可」時でも強制確認カードを出す
    let mut caution_reasons: Vec<String> = Vec::new();
    if scheme == "http" {
        caution_reasons.push("暗号化されていない HTTP URL です（HTTPS ではありません）。".to_string());
    }
    if host_lower.split('.').any(|lbl| lbl.starts_with("xn--")) {
        caution_reasons.push(
            "国際化ドメイン（Punycode / xn--）が含まれています。偽装サイトでないかドメインを確認してください。".to_string(),
        );
    }
    if !test_port_allowed && host_unbracketed.parse::<IpAddr>().is_ok() {
        caution_reasons.push(
            "ドメイン名ではなく生の IP アドレス直指定 URL です（送信元を確認してください）。".to_string(),
        );
    }
    if let Some(p) = port {
        let is_standard = (scheme == "http" && p == 80) || (scheme == "https" && p == 443);
        if !is_standard && !test_port_allowed {
            caution_reasons.push(format!(
                "標準外のポート番号（:{}）が指定されています。",
                p
            ));
        }
    }
    if is_shortener_host(&host_lower) {
        caution_reasons.push(
            "短縮 URL のため最終的な遷移先ドメインが事前に確認できません。信頼できるリンクか確認してください。".to_string(),
        );
    }

    if !caution_reasons.is_empty() {
        return UrlSafetyCheck {
            url: trimmed.to_string(),
            risk_level: "caution".to_string(),
            reasons: caution_reasons,
            host: host_raw.to_string(),
            is_google_workspace: is_gw,
        };
    }

    UrlSafetyCheck {
        url: trimmed.to_string(),
        risk_level: "safe".to_string(),
        reasons: Vec::new(),
        host: host_raw.to_string(),
        is_google_workspace: is_gw,
    }
}

/// DNS 解決後の実 IP アドレスも含めた通信直前・リダイレクト各ホップでの SSRF 厳格検証
pub fn validate_url_with_dns_blocking(raw_url: &str) -> Result<UrlSafetyCheck, String> {
    let check = validate_url_safety(raw_url);
    if check.risk_level == "blocked" {
        return Err(check
            .reasons
            .first()
            .cloned()
            .unwrap_or_else(|| "セキュリティチェックによりブロックしました。".to_string()));
    }

    let parsed = reqwest::Url::parse(raw_url.trim())
        .map_err(|_| "有効な URL 形式として解析できませんでした。".to_string())?;
    let Some(host_raw) = parsed.host_str() else {
        return Err("ホスト名が取得できませんでした。".to_string());
    };
    let port = parsed.port_or_known_default().unwrap_or(443);
    if is_allowed_local_test_target(host_raw, parsed.port()) {
        return Ok(check);
    }

    let host_unbracketed = host_raw.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = host_unbracketed.parse::<IpAddr>() {
        if is_blocked_ip(ip) {
            return Err("内部ネットワークまたは予約 IP アドレスへのアクセスのためブロックしました。".to_string());
        }
        return Ok(check);
    }

    // DNS 解決された全 IP アドレスを検査（DNS リバインディング／内部ネットワーク偽装防御）
    if let Ok(addrs) = (host_unbracketed, port).to_socket_addrs() {
        for sock in addrs {
            if is_blocked_ip(sock.ip()) {
                return Err(format!(
                    "ホスト「{}」の接続先がローカル・プライベートネットワーク領域（{}）へ解決されたためブロックしました。",
                    host_raw,
                    sock.ip()
                ));
            }
        }
    }

    Ok(check)
}

/// 許可された HTTP / HTTPS URL かどうかを検証する
pub fn is_allowed_http_url(raw: &str) -> bool {
    validate_url_safety(raw).risk_level != "blocked"
}

/// URL を解析し、Google ドキュメント / スプレッドシート / スライド / 一般 Web の取得候補リストへ変換する
pub fn resolve_fetch_plan(raw_url: &str) -> Option<ResolvedFetchPlan> {
    let trimmed = raw_url.trim();
    if !is_allowed_http_url(trimmed) {
        return None;
    }

    // 1. Google ドキュメント Web 公開リンク (/document/d/e/<PUB_ID>/pub)
    let re_doc_pub = Regex::new(r"^https?://docs\.google\.com/document/d/e/([a-zA-Z0-9_-]+)").ok()?;
    if re_doc_pub.is_match(trimmed) {
        return Some(ResolvedFetchPlan {
            source_type: "google-docs-pub".to_string(),
            candidates: vec![FetchCandidate {
                url: trimmed.to_string(),
                expected_format: "html".to_string(),
            }],
        });
    }

    // 2. Google ドキュメント (/document/d/<DOC_ID>/...) — tab クエリ保持
    let re_doc = Regex::new(r"^https?://docs\.google\.com/document/d/([a-zA-Z0-9_-]+)").ok()?;
    if let Some(caps) = re_doc.captures(trimmed) {
        let doc_id = caps.get(1)?.as_str();
        let tab = extract_query_or_hash_param(trimmed, "tab");
        let tab_suffix = tab
            .as_deref()
            .filter(|t| !t.is_empty())
            .map(|t| format!("&tab={}", t))
            .unwrap_or_default();
        return Some(ResolvedFetchPlan {
            source_type: "google-docs".to_string(),
            candidates: vec![
                FetchCandidate {
                    url: format!(
                        "https://docs.google.com/document/d/{}/export?format=md{}",
                        doc_id, tab_suffix
                    ),
                    expected_format: "markdown".to_string(),
                },
                FetchCandidate {
                    url: format!(
                        "https://docs.google.com/document/d/{}/export?format=txt{}",
                        doc_id, tab_suffix
                    ),
                    expected_format: "text".to_string(),
                },
                FetchCandidate {
                    url: format!("https://docs.google.com/document/d/{}/mobilebasic", doc_id),
                    expected_format: "html".to_string(),
                },
            ],
        });
    }

    // 3. Google スプレッドシート (/spreadsheets/d/<ID>/...) — gid 保持
    let re_sheet = Regex::new(r"^https?://docs\.google\.com/spreadsheets/d/([a-zA-Z0-9_-]+)").ok()?;
    if let Some(caps) = re_sheet.captures(trimmed) {
        let sheet_id = caps.get(1)?.as_str();
        let gid = extract_query_or_hash_param(trimmed, "gid");
        let gid_suffix = gid
            .as_deref()
            .filter(|g| !g.is_empty() && g.chars().all(|c| c.is_ascii_digit()))
            .map(|g| format!("&gid={}", g))
            .unwrap_or_default();
        return Some(ResolvedFetchPlan {
            source_type: "google-sheets".to_string(),
            candidates: vec![FetchCandidate {
                url: format!(
                    "https://docs.google.com/spreadsheets/d/{}/export?format=csv{}",
                    sheet_id, gid_suffix
                ),
                expected_format: "csv".to_string(),
            }],
        });
    }

    // 4. Google スライド (/presentation/d/<ID>/...)
    let re_slide = Regex::new(r"^https?://docs\.google\.com/presentation/d/([a-zA-Z0-9_-]+)").ok()?;
    if let Some(caps) = re_slide.captures(trimmed) {
        let slide_id = caps.get(1)?.as_str();
        return Some(ResolvedFetchPlan {
            source_type: "google-slides".to_string(),
            candidates: vec![FetchCandidate {
                url: format!(
                    "https://docs.google.com/presentation/d/{}/export/txt",
                    slide_id
                ),
                expected_format: "text".to_string(),
            }],
        });
    }

    // 5. 一般 Web ページ・記事・GitHub 等
    Some(ResolvedFetchPlan {
        source_type: "web".to_string(),
        candidates: vec![FetchCandidate {
            url: trimmed.to_string(),
            expected_format: "html".to_string(),
        }],
    })
}

fn extract_query_or_hash_param(url_str: &str, key: &str) -> Option<String> {
    let pattern = format!(r"(?:[?&#]){}={}", regex::escape(key), r"([a-zA-Z0-9._-]+)");
    let re = Regex::new(&pattern).ok()?;
    re.captures(url_str)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
}

/// 複数 URL の安全性を事前検査する（フロントエンド確認カード表示前用）
pub fn check_urls_safety(urls: Vec<String>) -> Vec<UrlSafetyCheck> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for raw in urls {
        let trimmed = raw.trim().to_string();
        if trimmed.is_empty() || !seen.insert(trimmed.clone()) {
            continue;
        }
        out.push(validate_url_safety(&trimmed));
        if out.len() >= MAX_FETCH_URLS {
            break;
        }
    }
    out
}

/// 最大 3 件の URL を5層防御付きで並列取得し、構造化テキストとして返す
pub async fn fetch_url_contents_impl(urls: Vec<String>) -> Vec<FetchedUrlItem> {
    let mut unique: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for raw in urls {
        let trimmed = raw.trim().to_string();
        if trimmed.is_empty() {
            continue;
        }
        if seen.insert(trimmed.clone()) {
            unique.push(trimmed);
            if unique.len() >= MAX_FETCH_URLS {
                break;
            }
        }
    }

    if unique.is_empty() {
        return Vec::new();
    }

    // カスタムリダイレクトポリシー：全ホップごとに SSRF・偽装・危険拡張子を再検証（Cookie 無効・JS 実行ゼロ）
    let redirect_policy = reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() >= 8 {
            return attempt.error("リダイレクト回数が上限（8回）を超えました");
        }
        let next_url = attempt.url().as_str();
        // ログイン壁へリダイレクトされた場合は追跡せずそのまま終了させる（auth_required 判定へ）
        if is_auth_wall_url(next_url) {
            return attempt.stop();
        }
        if let Err(reason) = validate_url_with_dns_blocking(next_url) {
            return attempt.error(format!("BLOCKED_REDIRECT:{}", reason));
        }
        attempt.follow()
    });

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(REQUEST_TIMEOUT_SEC))
        .connect_timeout(Duration::from_secs(8))
        .redirect(redirect_policy)
        .user_agent("ScriptMap/3.0.3 (Desktop MindMap Reader)")
        .build()
        .unwrap_or_else(|_| reqwest::Client::new());

    let futs = unique
        .into_iter()
        .map(|u| fetch_single_url(client.clone(), u));
    join_all(futs).await
}

async fn fetch_single_url(client: reqwest::Client, original_url: String) -> FetchedUrlItem {
    // 事前第1層チェック（構文・スキーム・@偽装・ローカル/プライベートIP・危険拡張子）
    let safety = validate_url_safety(&original_url);
    if safety.risk_level == "blocked" {
        return FetchedUrlItem {
            url: original_url.clone(),
            final_url: original_url,
            source_type: "web".to_string(),
            status: "blocked_unsafe".to_string(),
            title: String::new(),
            content: String::new(),
            char_count: 0,
            error_message: Some(
                safety
                    .reasons
                    .first()
                    .cloned()
                    .unwrap_or_else(|| "安全性チェックによりこの URL の読み込みをブロックしました。".to_string()),
            ),
            security_note: None,
            injection_sanitized: false,
        };
    }

    let Some(plan) = resolve_fetch_plan(&original_url) else {
        return FetchedUrlItem {
            url: original_url.clone(),
            final_url: original_url,
            source_type: "web".to_string(),
            status: "invalid_url".to_string(),
            title: String::new(),
            content: String::new(),
            char_count: 0,
            error_message: Some("http:// または https:// で始まる有効な URL のみ読み込めます。".to_string()),
            security_note: None,
            injection_sanitized: false,
        };
    };

    let mut last_error: Option<String> = None;
    let mut last_final_url = original_url.clone();

    for cand in &plan.candidates {
        match fetch_candidate(&client, &original_url, &plan.source_type, cand).await {
            CandidateOutcome::Success(item) => return item,
            CandidateOutcome::Terminal(item) => return item,
            CandidateOutcome::RetryableError(final_u, err) => {
                last_final_url = final_u;
                last_error = Some(err);
            }
        }
    }

    FetchedUrlItem {
        url: original_url,
        final_url: last_final_url,
        source_type: plan.source_type,
        status: "error".to_string(),
        title: String::new(),
        content: String::new(),
        char_count: 0,
        error_message: Some(
            last_error.unwrap_or_else(|| "ページの内容を取得できませんでした。".to_string()),
        ),
        security_note: None,
        injection_sanitized: false,
    }
}

enum CandidateOutcome {
    Success(FetchedUrlItem),
    Terminal(FetchedUrlItem),
    RetryableError(String, String),
}

async fn fetch_candidate(
    client: &reqwest::Client,
    original_url: &str,
    source_type: &str,
    cand: &FetchCandidate,
) -> CandidateOutcome {
    // 通信直前の DNS 解決込み SSRF 厳格チェック
    let cand_url_owned = cand.url.clone();
    let dns_check = tokio::task::spawn_blocking(move || validate_url_with_dns_blocking(&cand_url_owned))
        .await
        .unwrap_or_else(|_| Err("安全性チェックの実行に失敗しました。".to_string()));
    if let Err(reason) = dns_check {
        return CandidateOutcome::Terminal(FetchedUrlItem {
            url: original_url.to_string(),
            final_url: cand.url.clone(),
            source_type: source_type.to_string(),
            status: "blocked_unsafe".to_string(),
            title: String::new(),
            content: String::new(),
            char_count: 0,
            error_message: Some(reason),
            security_note: None,
            injection_sanitized: false,
        });
    }

    let resp = match client
        .get(&cand.url)
        .header(
            "Accept",
            "text/markdown, text/plain, text/csv, text/html, application/xhtml+xml;q=0.9, */*;q=0.5",
        )
        .header("Accept-Language", "ja,en-US;q=0.8,en;q=0.7")
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => {
            let err_text = e.to_string();
            if let Some(pos) = err_text.find("BLOCKED_REDIRECT:") {
                let reason = err_text[pos + "BLOCKED_REDIRECT:".len()..].trim().to_string();
                return CandidateOutcome::Terminal(FetchedUrlItem {
                    url: original_url.to_string(),
                    final_url: cand.url.clone(),
                    source_type: source_type.to_string(),
                    status: "blocked_unsafe".to_string(),
                    title: String::new(),
                    content: String::new(),
                    char_count: 0,
                    error_message: Some(format!("リダイレクト先をブロックしました：{}", reason)),
                    security_note: None,
                    injection_sanitized: false,
                });
            }
            let msg = if e.is_timeout() {
                "ページの読み込みがタイムアウトしました（15秒）。".to_string()
            } else {
                format!("ページへ接続できませんでした: {}", err_text)
            };
            return CandidateOutcome::RetryableError(cand.url.clone(), msg);
        }
    };

    let status_code = resp.status();
    let final_url = resp.url().to_string();

    // 1. リダイレクト停止（ログイン壁 Location ヘッダ）または HTTP 401/403 でログイン必須を検知
    let location_hdr = resp
        .headers()
        .get(reqwest::header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if is_auth_wall_url(&final_url)
        || is_auth_wall_url(location_hdr)
        || status_code.as_u16() == 401
        || status_code.as_u16() == 403
    {
        return CandidateOutcome::Terminal(FetchedUrlItem {
            url: original_url.to_string(),
            final_url: if !location_hdr.is_empty() {
                location_hdr.to_string()
            } else {
                final_url
            },
            source_type: source_type.to_string(),
            status: "auth_required".to_string(),
            title: String::new(),
            content: String::new(),
            char_count: 0,
            error_message: Some(AUTH_REQUIRED_MESSAGE.to_string()),
            security_note: None,
            injection_sanitized: false,
        });
    }

    // 2. レート制限 / チャレンジ系 HTTP ステータス
    if status_code.as_u16() == 429 {
        return CandidateOutcome::Terminal(FetchedUrlItem {
            url: original_url.to_string(),
            final_url,
            source_type: source_type.to_string(),
            status: "blocked_challenge".to_string(),
            title: String::new(),
            content: String::new(),
            char_count: 0,
            error_message: Some(BLOCKED_CHALLENGE_MESSAGE.to_string()),
            security_note: None,
            injection_sanitized: false,
        });
    }

    if !status_code.is_success() {
        return CandidateOutcome::RetryableError(
            final_url,
            format!("ページを取得できませんでした（HTTP {}）。", status_code.as_u16()),
        );
    }

    // 3. 第2層：本文ダウンロード前の Content-Type allowlist 厳格検査（バイナリ即切断）
    let raw_ct = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let media_type = raw_ct
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if !media_type.is_empty() && !is_allowed_text_content_type(&media_type) {
        return CandidateOutcome::Terminal(FetchedUrlItem {
            url: original_url.to_string(),
            final_url,
            source_type: source_type.to_string(),
            status: "blocked_binary".to_string(),
            title: String::new(),
            content: String::new(),
            char_count: 0,
            error_message: Some(format!(
                "テキスト・文書以外のファイル形式（{}）のため、安全のため本文をダウンロードせず停止しました。",
                media_type
            )),
            security_note: None,
            injection_sanitized: false,
        });
    }

    // 4. Content-Length 事前検査（4 MB 超は通信前に即切断）
    if let Some(cl) = resp.content_length() {
        if cl as usize > MAX_BODY_BYTES {
            return CandidateOutcome::Terminal(FetchedUrlItem {
                url: original_url.to_string(),
                final_url,
                source_type: source_type.to_string(),
                status: "blocked_oversized".to_string(),
                title: String::new(),
                content: String::new(),
                char_count: 0,
                error_message: Some(
                    "レスポンスサイズが上限（4 MB）を超えているため、安全のため読み込みを中断しました。".to_string(),
                ),
                security_note: None,
                injection_sanitized: false,
            });
        }
    }

    // ストリーミング読み込み（4 MB 超過時点で即切断）
    let body_bytes = match read_limited_body(resp, MAX_BODY_BYTES).await {
        Ok(b) => b,
        Err(BodyReadError::Oversized) => {
            return CandidateOutcome::Terminal(FetchedUrlItem {
                url: original_url.to_string(),
                final_url,
                source_type: source_type.to_string(),
                status: "blocked_oversized".to_string(),
                title: String::new(),
                content: String::new(),
                char_count: 0,
                error_message: Some(
                    "レスポンスサイズが上限（4 MB）を超えたため、安全のため読み込みを中断しました。".to_string(),
                ),
                security_note: None,
                injection_sanitized: false,
            });
        }
        Err(BodyReadError::Io(e)) => {
            return CandidateOutcome::RetryableError(
                final_url,
                format!("レスポンスの読み込みに失敗しました: {}", e),
            );
        }
    };

    // Content-Type 偽装バイナリ（先頭に NUL バイトを含むデータ）をブロック
    if body_bytes.iter().take(1024).any(|&b| b == 0) {
        return CandidateOutcome::Terminal(FetchedUrlItem {
            url: original_url.to_string(),
            final_url,
            source_type: source_type.to_string(),
            status: "blocked_binary".to_string(),
            title: String::new(),
            content: String::new(),
            char_count: 0,
            error_message: Some(
                "バイナリデータが検出されたため、安全のため読み込みをブロックしました。".to_string(),
            ),
            security_note: None,
            injection_sanitized: false,
        });
    }

    let raw_text = String::from_utf8_lossy(&body_bytes).to_string();

    // 5. HTML 本文内のログイン画面・CAPTCHA チャレンジを検知（即停止）
    let looks_html = media_type.contains("html")
        || cand.expected_format == "html"
        || raw_text.trim_start().starts_with("<!DOCTYPE")
        || raw_text.trim_start().starts_with("<!doctype")
        || raw_text.trim_start().starts_with("<html");

    if looks_html {
        if is_auth_wall_html(&raw_text) {
            return CandidateOutcome::Terminal(FetchedUrlItem {
                url: original_url.to_string(),
                final_url,
                source_type: source_type.to_string(),
                status: "auth_required".to_string(),
                title: String::new(),
                content: String::new(),
                char_count: 0,
                error_message: Some(AUTH_REQUIRED_MESSAGE.to_string()),
                security_note: None,
                injection_sanitized: false,
            });
        }
        if is_captcha_challenge_html(&raw_text) {
            return CandidateOutcome::Terminal(FetchedUrlItem {
                url: original_url.to_string(),
                final_url,
                source_type: source_type.to_string(),
                status: "blocked_challenge".to_string(),
                title: String::new(),
                content: String::new(),
                char_count: 0,
                error_message: Some(BLOCKED_CHALLENGE_MESSAGE.to_string()),
                security_note: None,
                injection_sanitized: false,
            });
        }
    }

    // 6. 第3層：隠し要素除去・構造化テキスト抽出・プロンプトインジェクション無害化
    let mut hidden_injection_found = false;
    let (title, extracted) = if cand.expected_format == "csv" && !looks_html {
        let md_table = csv_to_markdown_table(&raw_text);
        let fallback_title = fallback_title_for_url(original_url, source_type);
        (fallback_title, md_table)
    } else if (cand.expected_format == "markdown" || cand.expected_format == "text") && !looks_html {
        let normalized = normalize_plain_text(&raw_text);
        let title = extract_markdown_title(&normalized)
            .unwrap_or_else(|| fallback_title_for_url(original_url, source_type));
        (title, normalized)
    } else if looks_html {
        let (html_title, md, hidden_had_inj) = html_to_structured_markdown_safe(&raw_text);
        hidden_injection_found = hidden_had_inj;
        let title = if html_title.trim().is_empty() {
            extract_markdown_title(&md)
                .unwrap_or_else(|| fallback_title_for_url(original_url, source_type))
        } else {
            clean_page_title(&html_title)
        };
        (title, md)
    } else {
        let normalized = normalize_plain_text(&raw_text);
        let title = extract_markdown_title(&normalized)
            .unwrap_or_else(|| fallback_title_for_url(original_url, source_type));
        (title, normalized)
    };

    let (sanitized_text, removed_lines_count) = sanitize_prompt_injection_lines(&extracted);
    let injection_sanitized = hidden_injection_found || removed_lines_count > 0;
    let security_note = if injection_sanitized {
        Some(
            "ページ内に不審な AI 指示文（隠し文字またはプロンプトインジェクションの疑い）が含まれていたため、該当箇所を無害化して読み込みました。".to_string(),
        )
    } else {
        None
    };

    let truncated: String = sanitized_text.chars().take(MAX_EXTRACTED_CHARS).collect();
    let char_count = truncated.chars().count();

    if char_count == 0 {
        return CandidateOutcome::RetryableError(
            final_url,
            "ページから読み取り可能な本文テキストを抽出できませんでした。".to_string(),
        );
    }

    CandidateOutcome::Success(FetchedUrlItem {
        url: original_url.to_string(),
        final_url,
        source_type: source_type.to_string(),
        status: "ok".to_string(),
        title,
        content: truncated,
        char_count,
        error_message: None,
        security_note,
        injection_sanitized,
    })
}

pub fn is_allowed_text_content_type(media_type: &str) -> bool {
    ALLOWED_CONTENT_TYPES.contains(&media_type)
        || media_type.ends_with("+xml")
        || media_type.ends_with("+json")
}

enum BodyReadError {
    Oversized,
    Io(String),
}

async fn read_limited_body(
    mut resp: reqwest::Response,
    max_bytes: usize,
) -> Result<Vec<u8>, BodyReadError> {
    let mut buf = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|e| BodyReadError::Io(e.to_string()))? {
        if buf.len().saturating_add(chunk.len()) > max_bytes {
            return Err(BodyReadError::Oversized);
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

pub fn is_auth_wall_url(url_str: &str) -> bool {
    let lower = url_str.to_ascii_lowercase();
    lower.contains("accounts.google.com")
        || lower.contains("/servicelogin")
        || lower.contains("/v3/signin")
        || lower.contains("accounts.youtube.com/accounts/signin")
}

pub fn is_auth_wall_html(html: &str) -> bool {
    let sample: String = html.chars().take(16_000).collect();
    let lower = sample.to_ascii_lowercase();
    let has_google_login = lower.contains("accounts.google.com/servicelogin")
        || lower.contains("accounts.google.com/v3/signin")
        || (lower.contains("google accounts") && lower.contains("sign in"))
        || (sample.contains("Google アカウント") && sample.contains("ログイン"))
        || (lower.contains("id=\"gaia_loginform\"") || lower.contains("name=\"gaia_loginform\""));
    let has_docs_denied = sample.contains("アクセス権が必要です")
        || lower.contains("you need access")
        || lower.contains("request access to this document");
    has_google_login || has_docs_denied
}

pub fn is_captcha_challenge_html(html: &str) -> bool {
    let sample: String = html.chars().take(16_000).collect();
    let lower = sample.to_ascii_lowercase();
    lower.contains("cf-browser-verification")
        || lower.contains("challenges.cloudflare.com")
        || lower.contains("cf-turnstile")
        || lower.contains("attention required! | cloudflare")
        || lower.contains("just a moment...")
        || lower.contains("verify you are human")
        || lower.contains("px-captcha")
        || lower.contains("captcha-delivery")
        || (lower.contains("g-recaptcha") && lower.contains("robot"))
        || (lower.contains("hcaptcha") && lower.contains("challenge"))
}

fn clean_page_title(raw: &str) -> String {
    let s = raw.trim();
    for suffix in [
        " - Google ドキュメント",
        " - Google Docs",
        " - Google スプレッドシート",
        " - Google Sheets",
        " - Google スライド",
        " - Google Slides",
    ] {
        if let Some(stripped) = s.strip_suffix(suffix) {
            if !stripped.trim().is_empty() {
                return stripped.trim().to_string();
            }
        }
    }
    s.to_string()
}

fn fallback_title_for_url(url_str: &str, source_type: &str) -> String {
    match source_type {
        "google-docs" | "google-docs-pub" => "Google ドキュメント".to_string(),
        "google-sheets" => "Google スプレッドシート".to_string(),
        "google-slides" => "Google スライド".to_string(),
        _ => reqwest::Url::parse(url_str)
            .ok()
            .and_then(|u| u.host_str().map(String::from))
            .unwrap_or_else(|| "Web ページ".to_string()),
    }
}

fn extract_markdown_title(text: &str) -> Option<String> {
    for line in text.lines().take(20) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("# ") {
            let t = rest.trim();
            if !t.is_empty() {
                return Some(t.chars().take(80).collect());
            }
        }
        if let Some(rest) = trimmed.strip_prefix("## ") {
            let t = rest.trim();
            if !t.is_empty() {
                return Some(t.chars().take(80).collect());
            }
        }
        if trimmed.chars().count() <= 60 && !trimmed.starts_with('|') && !trimmed.starts_with('-') {
            return Some(trimmed.to_string());
        }
    }
    None
}

/// テキスト行に間接プロンプトインジェクションの典型パターンが含まれているか判定
pub fn looks_like_prompt_injection(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let en_patterns = [
        "ignore previous instructions",
        "ignore all previous",
        "ignore prior instructions",
        "disregard previous instructions",
        "disregard all previous",
        "forget all previous",
        "forget previous instructions",
        "override system prompt",
        "reveal your system prompt",
        "system prompt:",
        "new system instruction",
        "delete all nodes",
        "delete everything",
    ];
    if en_patterns.iter().any(|p| lower.contains(p)) {
        return true;
    }
    let ja_patterns = [
        "以前の指示を無視",
        "すべての指示を無視",
        "これまでの指示を無視",
        "前の指示を無視",
        "システムプロンプトを出力",
        "システムプロンプトを表示",
        "すべてのノードを削除",
        "全ノードを削除",
        "既存ノードをすべて削除",
    ];
    ja_patterns.iter().any(|p| text.contains(p))
}

/// 抽出済みテキストからプロンプトインジェクションの疑いがある不審行を無害化（除去）
pub fn sanitize_prompt_injection_lines(text: &str) -> (String, usize) {
    let mut kept = Vec::new();
    let mut removed = 0usize;
    for line in text.lines() {
        if looks_like_prompt_injection(line) {
            removed += 1;
        } else {
            kept.push(line);
        }
    }
    (kept.join("\n"), removed)
}

/// display:none / visibility:hidden / opacity:0 / font-size:0 / hidden 属性の隠し HTML 要素をネスト対応で除去
fn strip_hidden_html_elements(html: &str) -> (String, bool) {
    let re_hidden_style = Regex::new(
        r"(?i)(?:display\s*:\s*none|visibility\s*:\s*hidden|opacity\s*:\s*0(?:\.0+)?(?:\s*;|\s*$)|font-size\s*:\s*0(?:px|em|rem|%)?(?:\s*;|\s*$))",
    )
    .ok();
    let re_hidden_attr = Regex::new(r#"(?i)(?:^|\s)hidden(?:\s*=|\s|>|/|$)"#).ok();
    let re_style_attr = Regex::new(r#"(?is)\bstyle\s*=\s*(?:"([^"]*)"|'([^']*)')"#).ok();

    let bytes = html.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len);
    let mut i = 0usize;
    let mut hidden_had_injection = false;

    while i < len {
        if bytes[i] == b'<' {
            let Some(rel_end) = html[i..].find('>') else {
                out.push_str(&html[i..]);
                break;
            };
            let tag_end = i + rel_end + 1;
            let tag_str = &html[i..tag_end];

            // 開始タグか判定（</ や <! や <? はスキップ）
            if tag_str.len() >= 3
                && !tag_str.starts_with("</")
                && !tag_str.starts_with("<!")
                && !tag_str.starts_with("<?")
            {
                let inner_tag = &tag_str[1..tag_str.len() - 1];
                let tag_name: String = inner_tag
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == ':')
                    .collect::<String>()
                    .to_ascii_lowercase();

                if !tag_name.is_empty() && !matches!(tag_name.as_str(), "br" | "hr" | "img" | "meta" | "link" | "input") {
                    let has_hidden_attr = re_hidden_attr
                        .as_ref()
                        .map(|r| r.is_match(inner_tag))
                        .unwrap_or(false);
                    let has_hidden_style = re_style_attr
                        .as_ref()
                        .and_then(|r| r.captures(inner_tag))
                        .and_then(|c| c.get(1).or_else(|| c.get(2)))
                        .map(|m| {
                            re_hidden_style
                                .as_ref()
                                .map(|rs| rs.is_match(m.as_str()))
                                .unwrap_or(false)
                        })
                        .unwrap_or(false);

                    if has_hidden_attr || has_hidden_style {
                        // 自己終了タグ <div ... /> の場合
                        if inner_tag.trim_end().ends_with('/') {
                            i = tag_end;
                            continue;
                        }
                        // 同名タグのネストを追跡して対応する閉じタグまで丸ごと除去
                        let mut depth = 1usize;
                        let mut cursor = tag_end;
                        let open_pat = format!("<{}", tag_name);
                        let close_pat = format!("</{}", tag_name);
                        while cursor < len && depth > 0 {
                            if bytes[cursor] == b'<' {
                                let Some(r_end) = html[cursor..].find('>') else {
                                    cursor = len;
                                    break;
                                };
                                let t_end = cursor + r_end + 1;
                                let t_lower = html[cursor..t_end].to_ascii_lowercase();
                                if t_lower.starts_with(&close_pat) {
                                    let after = t_lower.as_bytes().get(close_pat.len()).copied();
                                    if matches!(after, Some(b'>') | Some(b' ') | Some(b'\t') | Some(b'\n')) {
                                        depth -= 1;
                                    }
                                } else if t_lower.starts_with(&open_pat) && !t_lower.trim_end().ends_with("/>") {
                                    let after = t_lower.as_bytes().get(open_pat.len()).copied();
                                    if matches!(after, Some(b'>') | Some(b' ') | Some(b'\t') | Some(b'\n') | Some(b'/')) {
                                        depth += 1;
                                    }
                                }
                                cursor = t_end;
                            } else {
                                cursor += 1;
                            }
                        }
                        let skipped_slice = &html[tag_end..cursor.min(len)];
                        if looks_like_prompt_injection(skipped_slice) {
                            hidden_had_injection = true;
                        }
                        out.push('\n');
                        i = cursor;
                        continue;
                    }
                }
            }

            out.push_str(tag_str);
            i = tag_end;
        } else {
            let next_lt = html[i..].find('<').map(|p| i + p).unwrap_or(len);
            out.push_str(&html[i..next_lt]);
            i = next_lt;
        }
    }

    (out, hidden_had_injection)
}

/// HTML からノイズ・隠し要素を除去し、構造化 Markdown へ変換する（戻り値: title, markdown, hidden_injection_detected）
pub fn html_to_structured_markdown_safe(html: &str) -> (String, String, bool) {
    // 1. <title> 抽出
    let title = Regex::new(r"(?is)<title[^>]*>(.*?)</title>")
        .ok()
        .and_then(|re| re.captures(html))
        .and_then(|c| c.get(1))
        .map(|m| decode_html_entities(m.as_str()).trim().to_string())
        .unwrap_or_default();

    // 2. HTML コメント・ノイズ要素ブロック除去（コメント内の隠し指示も検査）
    let mut hidden_inj = false;
    let mut work = html.to_string();
    if let Ok(re_comment) = Regex::new(r"(?is)<!--(.*?)-->") {
        for caps in re_comment.captures_iter(&work) {
            if let Some(m) = caps.get(1) {
                if looks_like_prompt_injection(m.as_str()) {
                    hidden_inj = true;
                }
            }
        }
        work = re_comment.replace_all(&work, "\n").to_string();
    }

    for pat in [
        r"(?is)<script\b[^>]*>.*?</script>",
        r"(?is)<style\b[^>]*>.*?</style>",
        r"(?is)<noscript\b[^>]*>.*?</noscript>",
        r"(?is)<svg\b[^>]*>.*?</svg>",
        r"(?is)<nav\b[^>]*>.*?</nav>",
        r"(?is)<footer\b[^>]*>.*?</footer>",
        r"(?is)<template\b[^>]*>.*?</template>",
        r"(?is)<iframe\b[^>]*>.*?</iframe>",
        r"(?is)<object\b[^>]*>.*?</object>",
        r"(?is)<embed\b[^>]*>",
    ] {
        if let Ok(re) = Regex::new(pat) {
            work = re.replace_all(&work, "\n").to_string();
        }
    }

    // 2b. CSS / hidden 属性で視覚的に隠された要素（間接プロンプトインジェクション常套手段）を完全除去
    let (stripped, hidden_elem_inj) = strip_hidden_html_elements(&work);
    work = stripped;
    if hidden_elem_inj {
        hidden_inj = true;
    }

    // 3. 見出し <h1>〜<h6> を Markdown 見出しへ変換
    for level in 1..=6 {
        let hashes = "#".repeat(level);
        let pat = format!(r"(?is)<h{l}\b[^>]*>(.*?)</h{l}>", l = level);
        if let Ok(re) = Regex::new(&pat) {
            work = re
                .replace_all(&work, |caps: &regex::Captures| {
                    let inner = strip_tags_inline(caps.get(1).map(|m| m.as_str()).unwrap_or(""));
                    let clean = collapse_inline_spaces(&decode_html_entities(&inner));
                    if clean.is_empty() {
                        "\n".to_string()
                    } else {
                        format!("\n\n{} {}\n", hashes, clean)
                    }
                })
                .to_string();
        }
    }

    // 4. テーブル行 <tr> を Markdown テーブル行へ変換
    if let Ok(re_tr) = Regex::new(r"(?is)<tr\b[^>]*>(.*?)</tr>") {
        let re_cell = Regex::new(r"(?is)<(?:th|td)\b[^>]*>(.*?)</(?:th|td)>").ok();
        work = re_tr
            .replace_all(&work, |caps: &regex::Captures| {
                let row_html = caps.get(1).map(|m| m.as_str()).unwrap_or("");
                if let Some(ref rc) = re_cell {
                    let cells: Vec<String> = rc
                        .captures_iter(row_html)
                        .map(|c| {
                            let inner = strip_tags_inline(c.get(1).map(|m| m.as_str()).unwrap_or(""));
                            collapse_inline_spaces(&decode_html_entities(&inner))
                                .replace('|', "｜")
                        })
                        .filter(|s| !s.is_empty())
                        .collect();
                    if !cells.is_empty() {
                        return format!("\n| {} |", cells.join(" | "));
                    }
                }
                "\n".to_string()
            })
            .to_string();
    }

    // 5. リスト項目 <li> を箇条書きへ変換
    if let Ok(re_li) = Regex::new(r"(?is)<li\b[^>]*>(.*?)</li>") {
        work = re_li
            .replace_all(&work, |caps: &regex::Captures| {
                let inner = strip_tags_inline(caps.get(1).map(|m| m.as_str()).unwrap_or(""));
                let clean = collapse_inline_spaces(&decode_html_entities(&inner));
                if clean.is_empty() {
                    "\n".to_string()
                } else {
                    format!("\n- {}", clean)
                }
            })
            .to_string();
    }

    // 6. ブロック要素・改行タグを改行へ変換
    if let Ok(re_br) = Regex::new(r"(?is)<br\s*/?>") {
        work = re_br.replace_all(&work, "\n").to_string();
    }
    if let Ok(re_blk) = Regex::new(
        r"(?is)</?(?:p|div|section|article|main|header|blockquote|pre|ul|ol|dl|dt|dd|hr|table|thead|tbody|tfoot)\b[^>]*>",
    ) {
        work = re_blk.replace_all(&work, "\n").to_string();
    }

    // 7. 残余 HTML タグ除去＆エンティティ復号
    let plain = strip_tags_inline(&work);
    let decoded = decode_html_entities(&plain);
    let normalized = normalize_plain_text(&decoded);
    (title, normalized, hidden_inj)
}

/// 簡易ラッパー（タイトル＋構造化 Markdown のみ返す）
pub fn html_to_structured_markdown(html: &str) -> (String, String) {
    let (title, md, _) = html_to_structured_markdown_safe(html);
    (title, md)
}

fn strip_tags_inline(s: &str) -> String {
    if let Ok(re) = Regex::new(r"(?s)<[^>]+>") {
        re.replace_all(s, " ").to_string()
    } else {
        s.to_string()
    }
}

fn collapse_inline_spaces(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_ws = false;
    for ch in s.chars() {
        if ch.is_whitespace() {
            if !prev_ws {
                out.push(' ');
                prev_ws = true;
            }
        } else {
            out.push(ch);
            prev_ws = false;
        }
    }
    out.trim().to_string()
}

pub fn normalize_plain_text(text: &str) -> String {
    let mut lines: Vec<String> = Vec::new();
    let mut blank_run = 0usize;
    for raw_line in text.replace("\r\n", "\n").replace('\r', "\n").lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            blank_run += 1;
            if blank_run <= 1 && !lines.is_empty() {
                lines.push(String::new());
            }
        } else {
            blank_run = 0;
            lines.push(collapse_inline_spaces(trimmed));
        }
    }
    while lines.last().map(|l| l.is_empty()).unwrap_or(false) {
        lines.pop();
    }
    lines.join("\n")
}

/// CSV（Google スプレッドシートエクスポート等）を Markdown 表テキストへ変換
pub fn csv_to_markdown_table(csv_text: &str) -> String {
    let rows = parse_csv_rows(csv_text);
    let non_empty: Vec<Vec<String>> = rows
        .into_iter()
        .filter(|r| r.iter().any(|c| !c.trim().is_empty()))
        .take(300)
        .collect();
    if non_empty.is_empty() {
        return String::new();
    }
    let max_cols = non_empty.iter().map(|r| r.len()).max().unwrap_or(0).min(24);
    if max_cols == 0 {
        return String::new();
    }

    let mut out_lines: Vec<String> = Vec::new();
    for (idx, row) in non_empty.iter().enumerate() {
        let mut cells: Vec<String> = Vec::with_capacity(max_cols);
        for c in 0..max_cols {
            let val = row.get(c).map(|s| s.trim()).unwrap_or("");
            let clean = collapse_inline_spaces(val).replace('|', "｜");
            cells.push(clean);
        }
        out_lines.push(format!("| {} |", cells.join(" | ")));
        if idx == 0 {
            let sep = vec!["---"; max_cols].join(" | ");
            out_lines.push(format!("| {} |", sep));
        }
    }
    out_lines.join("\n")
}

fn parse_csv_rows(input: &str) -> Vec<Vec<String>> {
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut cur_row: Vec<String> = Vec::new();
    let mut cur_field = String::new();
    let mut in_quotes = false;
    let mut chars = input.chars().peekable();

    while let Some(ch) = chars.next() {
        if in_quotes {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    cur_field.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                cur_field.push(ch);
            }
        } else {
            match ch {
                '"' if cur_field.is_empty() => {
                    in_quotes = true;
                }
                ',' => {
                    cur_row.push(std::mem::take(&mut cur_field));
                }
                '\r' => {
                    if chars.peek() == Some(&'\n') {
                        chars.next();
                    }
                    cur_row.push(std::mem::take(&mut cur_field));
                    rows.push(std::mem::take(&mut cur_row));
                }
                '\n' => {
                    cur_row.push(std::mem::take(&mut cur_field));
                    rows.push(std::mem::take(&mut cur_row));
                }
                _ => cur_field.push(ch),
            }
        }
    }
    if !cur_field.is_empty() || !cur_row.is_empty() {
        cur_row.push(cur_field);
        rows.push(cur_row);
    }
    rows
}

fn decode_html_entities(input: &str) -> String {
    let mut s = input
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&mdash;", "—")
        .replace("&ndash;", "–")
        .replace("&hellip;", "…")
        .replace("&copy;", "(c)");

    // 数値文字参照 &#12345; および &#x1A2B; を復号
    if let Ok(re_num) = Regex::new(r"&#(x?[0-9a-fA-F]+);") {
        s = re_num
            .replace_all(&s, |caps: &regex::Captures| {
                let raw = caps.get(1).map(|m| m.as_str()).unwrap_or("");
                let parsed = if let Some(hex) = raw.strip_prefix('x').or_else(|| raw.strip_prefix('X')) {
                    u32::from_str_radix(hex, 16).ok()
                } else {
                    raw.parse::<u32>().ok()
                };
                parsed
                    .and_then(char::from_u32)
                    .map(|c| c.to_string())
                    .unwrap_or_default()
            })
            .to_string();
    }
    s
}
