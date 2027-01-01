// 高速オンデバイス音響声紋特徴抽出（F0 + MFCC 20次元 + スペクトル重心/ロールオフ）
// ＆ オンライン・コサイン類似度話者クラスタリング ＆ Zoom 個別録音ファイル実名抽出

use serde::{Deserialize, Serialize};
use std::f32::consts::PI;
use std::path::Path;

pub const EMBEDDING_DIM: usize = 24;
const SAMPLE_RATE: f32 = 16_000.0;
const FRAME_LEN: usize = 400; // 25ms @ 16kHz
const HOP_LEN: usize = 160;   // 10ms @ 16kHz
const FFT_SIZE: usize = 512;
const NUM_MEL_BANKS: usize = 26;
const NUM_MFCC: usize = 20;

/// 話者ごとの声紋プロファイル（案件データ projects.json に永続化可能）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeakerProfile {
    pub id: String,
    pub name: String,
    pub centroid: Vec<f32>,
    #[serde(default = "default_profile_count")]
    pub count: u32,
}

fn default_profile_count() -> u32 {
    1
}

/// 1チャンクに対する話者分離結果
#[derive(Debug, Clone)]
pub struct DiarizationResult {
    pub speaker_id: String,
    pub speaker_name: String,
    pub similarity: f32,
    pub is_new: bool,
    pub profile: Option<SpeakerProfile>,
}

/// 単純・高速な Radix-2 FFT（実数入力 → 複素数出力、N = 512）
fn fft_512(re: &mut [f32; FFT_SIZE], im: &mut [f32; FFT_SIZE]) {
    // ビット反転並べ替え
    let mut j = 0usize;
    for i in 1..FFT_SIZE {
        let mut bit = FFT_SIZE >> 1;
        while (j & bit) != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }

    let mut len = 2usize;
    while len <= FFT_SIZE {
        let half = len >> 1;
        let angle = -2.0 * PI / (len as f32);
        let wlen_r = angle.cos();
        let wlen_i = angle.sin();
        let mut i = 0usize;
        while i < FFT_SIZE {
            let mut wr = 1.0f32;
            let mut wi = 0.0f32;
            for k in 0..half {
                let u_r = re[i + k];
                let u_i = im[i + k];
                let v_r = re[i + k + half] * wr - im[i + k + half] * wi;
                let v_i = re[i + k + half] * wi + im[i + k + half] * wr;
                re[i + k] = u_r + v_r;
                im[i + k] = u_i + v_i;
                re[i + k + half] = u_r - v_r;
                im[i + k + half] = u_i - v_i;
                let next_wr = wr * wlen_r - wi * wlen_i;
                wi = wr * wlen_i + wi * wlen_r;
                wr = next_wr;
            }
            i += len;
        }
        len <<= 1;
    }
}

fn hz_to_mel(hz: f32) -> f32 {
    2595.0 * (1.0 + hz / 700.0).log10()
}

fn mel_to_hz(mel: f32) -> f32 {
    700.0 * (10.0f32.powf(mel / 2595.0) - 1.0)
}

/// 26バンクのメルフィルタバンク重みテーブルを構築
fn build_mel_filterbank() -> Vec<Vec<(usize, f32)>> {
    let low_mel = hz_to_mel(80.0);
    let high_mel = hz_to_mel(7600.0);
    let mut mel_pts = [0.0f32; NUM_MEL_BANKS + 2];
    for (i, pt) in mel_pts.iter_mut().enumerate() {
        *pt = low_mel + (high_mel - low_mel) * (i as f32) / ((NUM_MEL_BANKS + 1) as f32);
    }
    let bins = FFT_SIZE / 2 + 1;
    let bin_pts: Vec<f32> = mel_pts
        .iter()
        .map(|&m| mel_to_hz(m) * (FFT_SIZE as f32) / SAMPLE_RATE)
        .collect();

    let mut bank = Vec::with_capacity(NUM_MEL_BANKS);
    for m in 0..NUM_MEL_BANKS {
        let left = bin_pts[m];
        let center = bin_pts[m + 1];
        let right = bin_pts[m + 2];
        let mut weights = Vec::new();
        for k in 0..bins {
            let kf = k as f32;
            let w = if kf >= left && kf <= center && center > left {
                (kf - left) / (center - left)
            } else if kf > center && kf <= right && right > center {
                (right - kf) / (right - center)
            } else {
                0.0
            };
            if w > 1e-6 {
                weights.push((k, w));
            }
        }
        bank.push(weights);
    }
    bank
}

/// 自己相関法によるフレーム基本周波数 F0 推定（70Hz〜380Hz、無声音は None）
fn estimate_frame_f0(frame: &[f32]) -> Option<f32> {
    let n = frame.len();
    if n < 240 {
        return None;
    }
    // 平均除去
    let mean = frame.iter().copied().sum::<f32>() / (n as f32);
    let mut energy = 0.0f32;
    let mut centered = [0.0f32; FRAME_LEN];
    for i in 0..n.min(FRAME_LEN) {
        let v = frame[i] - mean;
        centered[i] = v;
        energy += v * v;
    }
    if energy < 1e-5 {
        return None;
    }

    // 70Hz (~228 lag) 〜 380Hz (~42 lag)
    let min_lag = (SAMPLE_RATE / 380.0).floor() as usize; // 42
    let max_lag = ((SAMPLE_RATE / 70.0).ceil() as usize).min(n - 2); // 229

    let mut best_lag = 0usize;
    let mut best_corr = 0.0f32;
    for lag in min_lag..=max_lag {
        let mut sum = 0.0f32;
        let limit = n - lag;
        for i in 0..limit {
            sum += centered[i] * centered[i + lag];
        }
        let norm_corr = sum / energy;
        if norm_corr > best_corr {
            best_corr = norm_corr;
            best_lag = lag;
        }
    }

    if best_corr < 0.30 || best_lag == 0 {
        return None;
    }
    Some(SAMPLE_RATE / (best_lag as f32))
}

/// 16kHz モノラル PCM チャンクから 24次元 L2正規化声紋埋め込みベクトルを計算する
/// 構成: [log_f0_mean, log_f0_std, mfcc_1..mfcc_20, spectral_centroid, spectral_rolloff]
pub fn extract_voice_embedding(samples: &[f32]) -> Option<Vec<f32>> {
    if samples.len() < FRAME_LEN * 2 {
        return None;
    }

    // 最大 6 秒分をサンプリング（高速化かつ十分な統計量）
    let max_samples = (SAMPLE_RATE as usize) * 6;
    let slice = if samples.len() > max_samples {
        &samples[..max_samples]
    } else {
        samples
    };

    // ハミング窓
    let mut hamming = [0.0f32; FRAME_LEN];
    for (i, h) in hamming.iter_mut().enumerate() {
        *h = 0.54 - 0.46 * (2.0 * PI * (i as f32) / ((FRAME_LEN - 1) as f32)).cos();
    }

    let mel_bank = build_mel_filterbank();

    // DCT-II 行列（c1..c20 を取得：c0 は音量依存のため除外し話者音色に集中）
    let mut dct_cos = [[0.0f32; NUM_MEL_BANKS]; NUM_MFCC];
    for c in 0..NUM_MFCC {
        let k = (c + 1) as f32;
        for m in 0..NUM_MEL_BANKS {
            dct_cos[c][m] = (PI * k * ((m as f32) + 0.5) / (NUM_MEL_BANKS as f32)).cos();
        }
    }

    let mut f0_logs: Vec<f32> = Vec::new();
    let mut mfcc_sum = [0.0f64; NUM_MFCC];
    let mut centroid_sum = 0.0f64;
    let mut rolloff_sum = 0.0f64;
    let mut voiced_count = 0usize;

    // 全体の RMS から有声フレームしきい値を適応設定
    let global_rms = {
        let mut s = 0.0f64;
        for &x in slice {
            s += (x as f64) * (x as f64);
        }
        (s / slice.len() as f64).sqrt() as f32
    };
    if global_rms < 0.002 {
        return None;
    }
    let frame_rms_thresh = (global_rms * 0.32).max(0.004);

    let bins = FFT_SIZE / 2 + 1;
    let bin_hz = SAMPLE_RATE / (FFT_SIZE as f32);

    let mut pos = 0usize;
    while pos + FRAME_LEN <= slice.len() {
        let frame = &slice[pos..pos + FRAME_LEN];
        pos += HOP_LEN;

        let mut frame_sq = 0.0f32;
        for &x in frame {
            frame_sq += x * x;
        }
        let rms = (frame_sq / (FRAME_LEN as f32)).sqrt();
        if rms < frame_rms_thresh {
            continue;
        }

        // F0 推定
        if let Some(f0) = estimate_frame_f0(frame) {
            f0_logs.push(f0.ln());
        }

        // プリエンファシス (0.97) + ハミング窓 + ゼロパディング FFT
        let mut re = [0.0f32; FFT_SIZE];
        let mut im = [0.0f32; FFT_SIZE];
        let mut prev = 0.0f32;
        for i in 0..FRAME_LEN {
            let pre = frame[i] - 0.97 * prev;
            prev = frame[i];
            re[i] = pre * hamming[i];
        }
        fft_512(&mut re, &mut im);

        let mut power = [0.0f32; FFT_SIZE / 2 + 1];
        let mut total_power = 0.0f32;
        let mut weighted_freq = 0.0f32;
        for k in 0..bins {
            let p = re[k] * re[k] + im[k] * im[k];
            power[k] = p;
            total_power += p;
            weighted_freq += (k as f32) * bin_hz * p;
        }
        if total_power <= 1e-12 {
            continue;
        }

        // スペクトル重心（0..1 正規化）
        let centroid_hz = weighted_freq / total_power;
        centroid_sum += (centroid_hz / (SAMPLE_RATE * 0.5)).clamp(0.0, 1.0) as f64;

        // スペクトル 85% ロールオフ（0..1 正規化）
        let target_p = total_power * 0.85;
        let mut acc_p = 0.0f32;
        let mut rolloff_hz = SAMPLE_RATE * 0.5;
        for k in 0..bins {
            acc_p += power[k];
            if acc_p >= target_p {
                rolloff_hz = (k as f32) * bin_hz;
                break;
            }
        }
        rolloff_sum += (rolloff_hz / (SAMPLE_RATE * 0.5)).clamp(0.0, 1.0) as f64;

        // メル対数エネルギー + DCT-II で 20次元 MFCC
        let mut log_mel = [0.0f32; NUM_MEL_BANKS];
        for (m, weights) in mel_bank.iter().enumerate() {
            let mut e = 1e-10f32;
            for &(k, w) in weights {
                e += power[k] * w;
            }
            log_mel[m] = e.ln();
        }

        for c in 0..NUM_MFCC {
            let mut val = 0.0f32;
            for m in 0..NUM_MEL_BANKS {
                val += log_mel[m] * dct_cos[c][m];
            }
            mfcc_sum[c] += val as f64;
        }

        voiced_count += 1;
    }

    if voiced_count < 3 {
        return None;
    }

    let vc = voiced_count as f64;
    let (f0_mean_norm, f0_std_norm) = if !f0_logs.is_empty() {
        let mean = f0_logs.iter().copied().sum::<f32>() / (f0_logs.len() as f32);
        let var = f0_logs
            .iter()
            .map(|&x| {
                let d = x - mean;
                d * d
            })
            .sum::<f32>()
            / (f0_logs.len() as f32);
        // ln(160Hz) ≈ 5.075 を中心に ±0.6 レンジを正規化
        let norm_mean = ((mean - 5.075) / 0.45).clamp(-3.0, 3.0);
        let norm_std = (var.sqrt() / 0.25).clamp(0.0, 3.0);
        (norm_mean, norm_std)
    } else {
        (0.0, 0.0)
    };

    let mut vec = Vec::with_capacity(EMBEDDING_DIM);
    // F0 は話者識別力が非常に高いため強めの重み付け
    vec.push(f0_mean_norm * 2.4);
    vec.push(f0_std_norm * 0.9);

    for c in 0..NUM_MFCC {
        let avg = (mfcc_sum[c] / vc) as f32;
        // MFCC は次数が上がるほど分散が小さいため緩やかにスケーリング
        let scale = if c < 6 { 0.16 } else { 0.22 };
        vec.push((avg * scale).clamp(-4.0, 4.0));
    }

    let cent_avg = ((centroid_sum / vc) as f32 - 0.22) * 3.5;
    let roll_avg = ((rolloff_sum / vc) as f32 - 0.35) * 3.0;
    vec.push(cent_avg.clamp(-3.0, 3.0));
    vec.push(roll_avg.clamp(-3.0, 3.0));

    // L2 正規化
    let norm = vec.iter().map(|&x| x * x).sum::<f32>().sqrt();
    if norm < 1e-6 {
        return None;
    }
    for x in &mut vec {
        *x /= norm;
    }
    Some(vec)
}

/// 2つの正規化済みベクトルのコサイン類似度（-1.0〜1.0）
pub fn cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let mut dot = 0.0f32;
    let mut na = 0.0f32;
    let mut nb = 0.0f32;
    for i in 0..a.len() {
        dot += a[i] * b[i];
        na += a[i] * a[i];
        nb += b[i] * b[i];
    }
    let denom = (na * nb).sqrt();
    if denom < 1e-6 {
        0.0
    } else {
        (dot / denom).clamp(-1.0, 1.0)
    }
}

/// オンライン・コサイン類似度話者クラスタリング器（声紋名寄せ・プロファイル記憶対応）
pub struct OnlineSpeakerDiarizer {
    prefix: String,
    threshold: f32,
    clusters: Vec<SpeakerProfile>,
    next_index: usize,
    max_clusters: usize,
}

impl OnlineSpeakerDiarizer {
    pub fn new(prefix: &str, sensitivity: &str, seed_profiles: Vec<SpeakerProfile>) -> Self {
        let threshold = match sensitivity {
            "high" => 0.86, // 敏感：別話者に分かれやすい
            "low" => 0.70,  // 緩やか：同一話者にまとまりやすい
            _ => 0.78,      // 標準
        };
        let mut valid_profiles = Vec::new();
        for p in seed_profiles {
            if p.centroid.len() == EMBEDDING_DIM && !p.id.trim().is_empty() && !p.name.trim().is_empty() {
                valid_profiles.push(p);
            }
        }
        let next_index = valid_profiles.len() + 1;
        Self {
            prefix: if prefix.trim().is_empty() {
                "相手".to_string()
            } else {
                prefix.trim().to_string()
            },
            threshold,
            clusters: valid_profiles,
            next_index,
            max_clusters: 12,
        }
    }

    /// 1発話チャンクの音声から話者クラスタを推定・更新する
    pub fn assign_chunk(&mut self, samples: &[f32]) -> DiarizationResult {
        let Some(emb) = extract_voice_embedding(samples) else {
            // 極短音や無音に近いチャンクは直近または第1話者にフォールバック
            if let Some(first) = self.clusters.first() {
                return DiarizationResult {
                    speaker_id: first.id.clone(),
                    speaker_name: first.name.clone(),
                    similarity: 1.0,
                    is_new: false,
                    profile: None,
                };
            }
            let name = format!("{} 1", self.prefix);
            return DiarizationResult {
                speaker_id: "spk-1".to_string(),
                speaker_name: name,
                similarity: 0.0,
                is_new: false,
                profile: None,
            };
        };

        self.assign_embedding(&emb)
    }

    pub fn assign_embedding(&mut self, emb: &[f32]) -> DiarizationResult {
        let mut best_idx: Option<usize> = None;
        let mut best_sim = -2.0f32;
        for (i, cl) in self.clusters.iter().enumerate() {
            let sim = cosine_similarity(&cl.centroid, emb);
            if sim > best_sim {
                best_sim = sim;
                best_idx = Some(i);
            }
        }

        if let Some(idx) = best_idx {
            if best_sim >= self.threshold || self.clusters.len() >= self.max_clusters {
                let cl = &mut self.clusters[idx];
                // 移動平均でセントロイドを緩やかに更新（記憶済みプロファイルが崩れないよう重み上限 16）
                let w = (cl.count.min(16) as f32) / ((cl.count.min(16) + 1) as f32);
                let inv_w = 1.0 - w;
                let mut norm_sq = 0.0f32;
                for d in 0..EMBEDDING_DIM {
                    let v = cl.centroid[d] * w + emb[d] * inv_w;
                    cl.centroid[d] = v;
                    norm_sq += v * v;
                }
                let norm = norm_sq.sqrt().max(1e-6);
                for v in &mut cl.centroid {
                    *v /= norm;
                }
                cl.count = cl.count.saturating_add(1);
                return DiarizationResult {
                    speaker_id: cl.id.clone(),
                    speaker_name: cl.name.clone(),
                    similarity: best_sim,
                    is_new: false,
                    profile: Some(cl.clone()),
                };
            }
        }

        // 新規話者クラスタを作成
        let num = self.next_index;
        self.next_index += 1;
        let id = format!("spk-{}", num);
        let name = format!("{} {}", self.prefix, num);
        let profile = SpeakerProfile {
            id: id.clone(),
            name: name.clone(),
            centroid: emb.to_vec(),
            count: 1,
        };
        self.clusters.push(profile.clone());
        DiarizationResult {
            speaker_id: id,
            speaker_name: name,
            similarity: best_sim.max(0.0),
            is_new: true,
            profile: Some(profile),
        }
    }

    /// 録音中または後から話者名を実名（例: 見本さん）へ更新し、以後の発話にも自動適用する
    pub fn rename_speaker(&mut self, speaker_id: &str, new_name: &str) -> bool {
        let trimmed = new_name.trim();
        if trimmed.is_empty() {
            return false;
        }
        for cl in &mut self.clusters {
            if cl.id == speaker_id {
                cl.name = trimmed.to_string();
                return true;
            }
        }
        false
    }

    pub fn profiles(&self) -> Vec<SpeakerProfile> {
        self.clusters.clone()
    }
}

/// Zoom 個別録音フォルダ内のファイル名から参加者実名を抽出する
/// 例:
/// - "見本太郎.m4a" -> "見本太郎"
/// - "audio_only_1_見本さん.m4a" -> "見本さん"
/// - "audio1234567890_試験花子.m4a" -> "試験花子"
/// - "1_田中太郎_2026-03-01.wav" -> "田中太郎"
/// - "audio_見本さん_123456789.m4a" -> "見本さん"
pub fn extract_zoom_speaker_name(path: &Path) -> String {
    let raw_stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("話者")
        .trim();
    if raw_stem.is_empty() {
        return "話者".to_string();
    }

    let mut s = raw_stem.to_string();

    // 1. Zoom 定型プレフィックス除去（大文字小文字無視）
    let prefixes = [
        r"(?i)^audio[_\-\s]*only[_\-\s]*\d*[_\-\s]+",
        r"(?i)^audio[_\-\s]*\d+[_\-\s]+",
        r"(?i)^audio[_\-\s]+",
        r"(?i)^zoom[_\-\s]*\d*[_\-\s]+",
        r"^\d{1,3}[_\-.\s]+",
    ];
    for pat in prefixes {
        if let Ok(re) = regex::Regex::new(pat) {
            let next = re.replace(&s, "").trim().to_string();
            if !next.is_empty() {
                s = next;
            }
        }
    }

    // 2. 末尾の日時・連番・Zoom ID サフィックス除去
    let suffixes = [
        r"[_\-\s]+\d{4}[-_]?\d{2}[-_]?\d{2}(?:[T_\-\s]\d{2}[-_]?\d{2}(?:[-_]?\d{2})?)?$",
        r"[_\-\s]+\d{5,}$",
        r"(?i)[_\-\s]+audio[_\-\s]*only$",
        r"(?i)[_\-\s]+track\d*$",
    ];
    for pat in suffixes {
        if let Ok(re) = regex::Regex::new(pat) {
            let next = re.replace(&s, "").trim().to_string();
            if !next.is_empty() {
                s = next;
            }
        }
    }

    // 3. 残った先頭・末尾の記号を整理
    let cleaned = s.trim_matches(|c: char| c == '_' || c == '-' || c.is_whitespace());
    if cleaned.is_empty() {
        raw_stem.to_string()
    } else {
        cleaned.to_string()
    }
}
