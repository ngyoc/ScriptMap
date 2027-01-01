// クロスプラットフォーム音声入力（cpal: macOS CoreAudio / Windows WASAPI）・
// 20Hz リアルタイム波形/無音計測・VAD チャンク切り出し・純 Rust 音声ファイルデコード（symphonia）

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::f32::consts::PI;
use std::fs::File;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Mutex};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

pub const WHISPER_SAMPLE_RATE: u32 = 16_000;
pub const FRAME_SAMPLES_50MS: usize = 800; // 16000 * 0.05s = 50ms (20Hz)

/// マイク入力デバイス情報
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioInputDeviceInfo {
    pub uid: String,
    pub name: String,
    pub is_default: bool,
}

/// 20Hz（約 50ms ごと）に配信する音声レベル＆5バンド波形データ
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioLevelFrame {
    /// 正規化レベル（0.0〜1.0、既存 VU メーター互換）
    pub level: f32,
    /// 生 RMS
    pub rms: f32,
    /// フレーム内ピーク振幅
    pub peak: f32,
    /// 5段階周波数バンド（0.0〜1.0）
    pub bands: [f32; 5],
    /// 無音継続秒数（しきい値未満の連続時間）
    pub silence_sec: f64,
    /// システム音声（相手チャンネル）の正規化レベル（「通話相手も」で録っているときのみ >0）
    #[serde(default)]
    pub system_level: f32,
    /// 通話相手の音が届いていない秒数。取り込んでいない・相手をミュート中は None
    #[serde(default)]
    pub system_silence_sec: Option<f64>,
}

/// VAD によって切り出された発話チャンク
#[derive(Debug, Clone)]
pub struct AudioChunk {
    pub samples: Vec<f32>,
    pub rms: f32,
    pub start_sec: f64,
    pub end_sec: f64,
    /// 切り出した時点のミュート世代（ChannelGate::epoch）
    pub epoch: u64,
}

/// 利用可能なマイク入力デバイス一覧を取得（CoreAudio / WASAPI 共通）
pub fn list_input_devices() -> Vec<AudioInputDeviceInfo> {
    let host = cpal::default_host();
    let default_name = host
        .default_input_device()
        .and_then(|d| d.name().ok());

    let mut result = Vec::new();
    if let Ok(devices) = host.input_devices() {
        for (idx, dev) in devices.enumerate() {
            let name = dev.name().unwrap_or_else(|_| format!("マイク {}", idx + 1));
            let is_default = default_name.as_deref() == Some(name.as_str());
            result.push(AudioInputDeviceInfo {
                uid: name.clone(),
                name,
                is_default,
            });
        }
    }
    result
}

/// 指定 UID（デバイス名）または既定の入力デバイスを解決
fn resolve_input_device(device_uid: Option<&str>) -> Result<cpal::Device, String> {
    let host = cpal::default_host();
    if let Some(uid) = device_uid {
        let trimmed = uid.trim();
        if !trimmed.is_empty() && trimmed != "__system_default__" {
            if let Ok(devices) = host.input_devices() {
                for dev in devices {
                    if let Ok(name) = dev.name() {
                        if name == trimmed {
                            return Ok(dev);
                        }
                    }
                }
            }
        }
    }
    host.default_input_device()
        .ok_or_else(|| "利用可能なマイク入力デバイスが見つかりません".to_string())
}

/// 線形補間リサンプラー（任意サンプルレート・任意チャンネル → 16kHz モノラル f32）
pub struct StreamingResampler {
    in_rate: f64,
    channels: usize,
    phase: f64,
    last_sample: f32,
}

impl StreamingResampler {
    pub fn new(in_rate: u32, channels: usize) -> Self {
        Self {
            in_rate: in_rate.max(8000) as f64,
            channels: channels.max(1),
            phase: 0.0,
            last_sample: 0.0,
        }
    }

    pub fn push_interleaved(&mut self, interleaved: &[f32], out: &mut Vec<f32>) {
        if interleaved.is_empty() {
            return;
        }
        let frames = interleaved.len() / self.channels;
        if frames == 0 {
            return;
        }

        // モノラル化
        let mut mono = Vec::with_capacity(frames);
        if self.channels == 1 {
            mono.extend_from_slice(&interleaved[..frames]);
        } else {
            let inv_ch = 1.0 / (self.channels as f32);
            for f in 0..frames {
                let mut sum = 0.0f32;
                let base = f * self.channels;
                for c in 0..self.channels {
                    sum += interleaved[base + c];
                }
                mono.push(sum * inv_ch);
            }
        }

        if (self.in_rate - WHISPER_SAMPLE_RATE as f64).abs() < 1.0 {
            out.extend_from_slice(&mono);
            if let Some(&last) = mono.last() {
                self.last_sample = last;
            }
            return;
        }

        let step = self.in_rate / (WHISPER_SAMPLE_RATE as f64);
        let len_f = mono.len() as f64;
        while self.phase < len_f {
            let idx = self.phase.floor() as isize;
            let frac = (self.phase - (idx as f64)) as f32;
            let s0 = if idx < 0 {
                self.last_sample
            } else {
                mono[idx as usize]
            };
            let s1 = if idx + 1 < mono.len() as isize {
                mono[(idx + 1) as usize]
            } else {
                s0
            };
            out.push(s0 + (s1 - s0) * frac);
            self.phase += step;
        }
        self.phase -= len_f;
        if let Some(&last) = mono.last() {
            self.last_sample = last;
        }
    }
}

/// 50ms フレームから Goertzel 法で 5 帯域の声のエネルギー（0.0〜1.0）を計算
fn compute_voice_bands(frame: &[f32]) -> [f32; 5] {
    // 人間の声の主要帯域: 180Hz, 450Hz, 1000Hz, 2100Hz, 4000Hz
    const FREQS: [f32; 5] = [180.0, 450.0, 1000.0, 2100.0, 4000.0];
    let n = frame.len() as f32;
    if n <= 1.0 {
        return [0.0; 5];
    }
    let sr = WHISPER_SAMPLE_RATE as f32;
    let mut bands = [0.0f32; 5];

    for (i, &freq) in FREQS.iter().enumerate() {
        let omega = 2.0 * PI * freq / sr;
        let coeff = 2.0 * omega.cos();
        let mut s_prev = 0.0f32;
        let mut s_prev2 = 0.0f32;
        for &x in frame {
            let s = x + coeff * s_prev - s_prev2;
            s_prev2 = s_prev;
            s_prev = s;
        }
        let power = (s_prev2 * s_prev2 + s_prev * s_prev - coeff * s_prev * s_prev2).max(0.0);
        let mag = (power.sqrt() / (n * 0.5)).max(0.0);
        // 対数圧縮で見やすい 0.0〜1.0 レンジへ正規化
        let scaled = ((mag * 28.0).ln_1p() / 2.6).clamp(0.0, 1.0);
        bands[i] = scaled;
    }
    bands
}

fn compute_rms_and_peak(frame: &[f32]) -> (f32, f32) {
    if frame.is_empty() {
        return (0.0, 0.0);
    }
    let mut sum_sq = 0.0f32;
    let mut peak = 0.0f32;
    for &x in frame {
        sum_sq += x * x;
        let a = x.abs();
        if a > peak {
            peak = a;
        }
    }
    ((sum_sq / frame.len() as f32).sqrt(), peak)
}

/// 50ms ごとの音量の並びから、終わりの約4秒の中でいちばん静かな所（言葉の切れ目らしい所）のフレーム番号を返す
fn quiet_cut_frame(rms: &[f32]) -> usize {
    let n = rms.len();
    if n < 60 {
        return n;
    }
    let mut best = n;
    let mut best_score = f32::MAX;
    for i in (n / 2).max(n.saturating_sub(80))..(n - 2) {
        // 前後を含めた250ミリ秒の平均で見て、子音の一瞬の弱まりを切れ目と取り違えないようにする
        let score = rms[i - 2..=i + 2].iter().sum::<f32>() / 5.0;
        if score <= best_score {
            best_score = score;
            best = i;
        }
    }
    (best + 1).min(n)
}

/// 1系統分（自分のマイク／通話相手の音）のミュート状態。
/// ミュートを押すたびに epoch を進め、それより前にためた音・推論待ちの音を古い物として捨てられるようにする
#[derive(Debug, Default)]
pub struct ChannelGate {
    muted: AtomicBool,
    epoch: AtomicU64,
}

impl ChannelGate {
    pub fn set_muted(&self, muted: bool) {
        let was = self.muted.swap(muted, Ordering::SeqCst);
        if muted && !was {
            self.epoch.fetch_add(1, Ordering::SeqCst);
        }
    }

    pub fn is_muted(&self) -> bool {
        self.muted.load(Ordering::SeqCst)
    }

    pub fn epoch(&self) -> u64 {
        self.epoch.load(Ordering::SeqCst)
    }

    /// 切り出した時点の epoch がいまも有効か（ミュート後は false）
    pub fn accepts(&self, epoch: u64) -> bool {
        !self.is_muted() && self.epoch() == epoch
    }
}

/// 音声エネルギー（RMS）で発話区間を自動切り出しするセグメンタ（250ms プリロール・小声語尾保持・実時間経過秒追跡＆無音計測付き）
pub struct SpeechChunkSegmenter {
    threshold: f32,
    continue_threshold: f32,
    silence_frames: usize,
    max_frames: usize,
    min_voiced_frames: usize,
    preroll_frames: usize,

    carry: Vec<f32>,
    preroll: VecDeque<Vec<f32>>,
    buffer: Vec<f32>,
    frames_in_buffer: usize,
    /// buffer の各フレームの音量。長い発話を切る場所を探すのに使う
    frame_rms: Vec<f32>,
    voiced_frames: usize,
    silence_count: usize,
    is_speaking: bool,
    /// 長い発話を途中で切った続きか（短くても捨てない）
    is_continuation: bool,
    total_processed_frames: usize,
    current_chunk_start_frame: usize,
    continuous_silence_frames: usize,

    gate: Option<Arc<ChannelGate>>,
    gate_epoch: u64,
    muted_samples: usize,
}

impl SpeechChunkSegmenter {
    pub const PREROLL_FRAMES: usize = 5; // 5フレーム × 50ms = 250ms（4,000 samples @ 16kHz）
    /// これより短い発話は「えーと、」のような言いかけが多いので、無音を長めに待って続きとつなぐ
    const SHORT_UTTERANCE_FRAMES: usize = 40; // 2秒

    pub fn new(threshold: f32, silence_sec: f64, max_chunk_sec: f64) -> Self {
        let clamped_th = threshold.clamp(0.002, 0.1);
        let silence_frames = ((silence_sec.clamp(0.3, 2.0) / 0.05).round() as usize).max(6);
        let max_frames = ((max_chunk_sec.clamp(4.0, 20.0) / 0.05).round() as usize).max(60);
        Self {
            threshold: clamped_th,
            // 発話継続中の小声語尾が途切れないよう継続しきい値にヒステリシスを持たせる
            continue_threshold: (clamped_th * 0.72).max(0.002),
            silence_frames,
            max_frames,
            min_voiced_frames: 4, // 0.20秒
            preroll_frames: Self::PREROLL_FRAMES,
            carry: Vec::new(),
            preroll: VecDeque::with_capacity(Self::PREROLL_FRAMES + 1),
            buffer: Vec::new(),
            frames_in_buffer: 0,
            frame_rms: Vec::new(),
            voiced_frames: 0,
            silence_count: 0,
            is_speaking: false,
            is_continuation: false,
            total_processed_frames: 0,
            current_chunk_start_frame: 0,
            continuous_silence_frames: 0,
            gate: None,
            gate_epoch: 0,
            muted_samples: 0,
        }
    }

    /// ミュート状態を参照させる（録音中の切り替えに使う）
    pub fn with_gate(mut self, gate: Option<Arc<ChannelGate>>) -> Self {
        self.gate_epoch = gate.as_ref().map(|g| g.epoch()).unwrap_or(0);
        self.gate = gate;
        self
    }

    /// ためている音（端数・プリロール・切り出し途中）を捨てる
    fn discard_pending(&mut self) {
        self.carry.clear();
        self.preroll.clear();
        self.buffer = Vec::new();
        self.frames_in_buffer = 0;
        self.frame_rms.clear();
        self.voiced_frames = 0;
        self.silence_count = 0;
        self.is_speaking = false;
        self.is_continuation = false;
        self.continuous_silence_frames = 0;
    }

    /// ミュートの切り替えを反映し、いまミュート中かを返す
    fn sync_gate(&mut self) -> bool {
        let Some(gate) = self.gate.as_ref() else {
            return false;
        };
        let epoch = gate.epoch();
        let muted = gate.is_muted();
        if epoch != self.gate_epoch {
            self.gate_epoch = epoch;
            self.discard_pending();
        }
        muted
    }

    pub fn push(&mut self, samples: &[f32]) -> (Vec<AudioChunk>, Vec<AudioLevelFrame>) {
        let mut chunks = Vec::new();
        let mut levels = Vec::new();

        if self.sync_gate() {
            // ミュート中は音を読み捨て、時刻だけ進める（解除後の発話時刻をずらさないため）
            self.muted_samples += samples.len();
            while self.muted_samples >= FRAME_SAMPLES_50MS {
                self.muted_samples -= FRAME_SAMPLES_50MS;
                self.total_processed_frames += 1;
                levels.push(AudioLevelFrame {
                    level: 0.0,
                    rms: 0.0,
                    peak: 0.0,
                    bands: [0.0; 5],
                    silence_sec: 0.0,
                    system_level: 0.0,
                    system_silence_sec: None,
                });
            }
            return (chunks, levels);
        }

        let input: Vec<f32> = if self.carry.is_empty() {
            samples.to_vec()
        } else {
            let mut v = Vec::with_capacity(self.carry.len() + samples.len());
            v.extend_from_slice(&self.carry);
            v.extend_from_slice(samples);
            self.carry.clear();
            v
        };

        let mut pos = 0;
        while input.len() - pos >= FRAME_SAMPLES_50MS {
            let frame = &input[pos..pos + FRAME_SAMPLES_50MS];
            let (rms, peak) = compute_rms_and_peak(frame);
            let bands = compute_voice_bands(frame);

            if rms >= self.threshold {
                self.continuous_silence_frames = 0;
            } else {
                self.continuous_silence_frames += 1;
            }

            let level = (rms * 14.0).clamp(0.0, 1.0);
            levels.push(AudioLevelFrame {
                level,
                rms,
                peak,
                bands,
                silence_sec: self.continuous_silence_frames as f64 * 0.05,
                system_level: 0.0,
                system_silence_sec: None,
            });

            if let Some(chunk) = self.step(frame, rms) {
                chunks.push(chunk);
            }
            self.total_processed_frames += 1;
            pos += FRAME_SAMPLES_50MS;
        }

        if pos < input.len() {
            self.carry.extend_from_slice(&input[pos..]);
        }

        (chunks, levels)
    }

    pub fn drain(&mut self) -> Option<AudioChunk> {
        // 停止の直前にミュートされていたら、残りの音は捨てる
        self.sync_gate();
        // 停止時に一時 PCM キャリー・プリロールバッファの確保済み容量も含めて完全解放する
        self.carry = Vec::new();
        self.preroll.clear();
        self.preroll.shrink_to_fit();
        if self.frames_in_buffer > 0 {
            self.flush()
        } else {
            self.buffer = Vec::new();
            None
        }
    }

    fn step(&mut self, frame: &[f32], rms: f32) -> Option<AudioChunk> {
        if !self.is_speaking {
            if rms >= self.threshold {
                // 発話開始：直前 250ms（最大5フレーム）のプリロール音声を先頭付与して語頭子音欠落を防止
                let pre_count = self.preroll.len();
                self.current_chunk_start_frame = self.total_processed_frames.saturating_sub(pre_count);
                while let Some(pre_frame) = self.preroll.pop_front() {
                    self.buffer.extend_from_slice(&pre_frame);
                    self.frames_in_buffer += 1;
                    self.frame_rms.push(0.0);
                }
                self.silence_count = 0;
                self.is_speaking = true;
                self.buffer.extend_from_slice(frame);
                self.frames_in_buffer += 1;
                self.frame_rms.push(rms);
                self.voiced_frames += 1;
            } else {
                // 待機中：直近 preroll_frames 分だけリングバッファに保持
                if self.preroll_frames > 0 {
                    if self.preroll.len() >= self.preroll_frames {
                        self.preroll.pop_front();
                    }
                    self.preroll.push_back(frame.to_vec());
                }
            }
        } else if rms >= self.continue_threshold {
            self.silence_count = 0;
            self.buffer.extend_from_slice(frame);
            self.frames_in_buffer += 1;
            self.frame_rms.push(rms);
            if rms >= self.threshold {
                self.voiced_frames += 1;
            }
            if self.frames_in_buffer >= self.max_frames {
                return self.split_at_quiet_point();
            }
        } else {
            // 末尾余韻（silence_frames 中の音声）もバッファに保持して小声語尾切れを防ぐ
            self.buffer.extend_from_slice(frame);
            self.frames_in_buffer += 1;
            self.frame_rms.push(rms);
            self.silence_count += 1;
            let wait = if self.voiced_frames < Self::SHORT_UTTERANCE_FRAMES && !self.is_continuation {
                self.silence_frames * 3 / 2
            } else {
                self.silence_frames
            };
            if self.silence_count >= wait {
                return self.flush();
            }
            if self.frames_in_buffer >= self.max_frames {
                return self.split_at_quiet_point();
            }
        }
        None
    }

    /// 長さの上限に達したら、言葉の途中で切らないよう、終わり近くでいちばん静かな所で切り、残りを次へ回す
    fn split_at_quiet_point(&mut self) -> Option<AudioChunk> {
        let cut = quiet_cut_frame(&self.frame_rms);
        let tail = self.buffer.split_off((cut * FRAME_SAMPLES_50MS).min(self.buffer.len()));
        let tail_rms = self.frame_rms.split_off(cut);
        self.frames_in_buffer = cut;
        self.voiced_frames = self.frame_rms.iter().filter(|r| **r >= self.threshold).count();
        let next_start = self.current_chunk_start_frame + cut;
        let chunk = self.flush();

        if !tail_rms.is_empty() {
            self.current_chunk_start_frame = next_start;
            self.frames_in_buffer = tail_rms.len();
            self.voiced_frames = tail_rms.iter().filter(|r| **r >= self.threshold).count();
            self.silence_count = tail_rms.iter().rev().take_while(|r| **r < self.continue_threshold).count();
            self.is_speaking = true;
            self.is_continuation = true;
            self.buffer = tail;
            self.frame_rms = tail_rms;
        }
        chunk
    }

    fn flush(&mut self) -> Option<AudioChunk> {
        let min_voiced = if self.is_continuation { 2 } else { self.min_voiced_frames };
        let samples = std::mem::take(&mut self.buffer);
        let voiced = self.voiced_frames;
        let start_sec = self.current_chunk_start_frame as f64 * 0.05;
        let end_sec = (self.current_chunk_start_frame + self.frames_in_buffer) as f64 * 0.05;
        self.frames_in_buffer = 0;
        self.frame_rms.clear();
        self.voiced_frames = 0;
        self.silence_count = 0;
        self.is_speaking = false;
        self.is_continuation = false;
        self.preroll.clear();

        if voiced < min_voiced || samples.is_empty() {
            return None;
        }
        let (rms, _) = compute_rms_and_peak(&samples);
        Some(AudioChunk {
            samples,
            rms,
            start_sec,
            end_sec,
            epoch: self.gate_epoch,
        })
    }
}

/// cpal ストリームは !Send（CoreAudio/WASAPI）なので専用スレッドで保持・停止制御する
pub struct AudioCaptureHandle {
    stop_tx: Option<mpsc::Sender<()>>,
    join: Option<std::thread::JoinHandle<Option<AudioChunk>>>,
}

impl AudioCaptureHandle {
    pub fn start<FLevel, FChunk>(
        device_uid: Option<String>,
        threshold: f32,
        silence_sec: f64,
        max_chunk_sec: f64,
        gate: Option<Arc<ChannelGate>>,
        on_level: FLevel,
        on_chunk: FChunk,
    ) -> Result<Self, String>
    where
        FLevel: Fn(AudioLevelFrame) + Send + Sync + 'static,
        FChunk: Fn(AudioChunk) + Send + Sync + 'static,
    {
        let (init_tx, init_rx) = mpsc::channel::<Result<(), String>>();
        let (stop_tx, stop_rx) = mpsc::channel::<()>();

        let join = std::thread::Builder::new()
            .name("scriptmap-audio-capture".to_string())
            .spawn(move || {
                let device = match resolve_input_device(device_uid.as_deref()) {
                    Ok(d) => d,
                    Err(e) => {
                        let _ = init_tx.send(Err(e));
                        return None;
                    }
                };
                let default_cfg = match device.default_input_config() {
                    Ok(c) => c,
                    Err(e) => {
                        let _ = init_tx.send(Err(format!("マイク設定の取得に失敗しました: {}", e)));
                        return None;
                    }
                };

                let sample_rate = default_cfg.sample_rate().0;
                let channels = default_cfg.channels() as usize;
                let sample_format = default_cfg.sample_format();
                let stream_config: cpal::StreamConfig = default_cfg.into();

                let state = Arc::new(Mutex::new((
                    StreamingResampler::new(sample_rate, channels),
                    SpeechChunkSegmenter::new(threshold, silence_sec, max_chunk_sec).with_gate(gate),
                    Vec::<f32>::with_capacity(4096),
                )));

                let on_level = Arc::new(on_level);
                let on_chunk = Arc::new(on_chunk);

                let process_f32 = {
                    let state = Arc::clone(&state);
                    let on_level = Arc::clone(&on_level);
                    let on_chunk = Arc::clone(&on_chunk);
                    move |data: &[f32]| {
                        if let Ok(mut guard) = state.lock() {
                            let (resampler, segmenter, scratch) = &mut *guard;
                            scratch.clear();
                            resampler.push_interleaved(data, scratch);
                            if !scratch.is_empty() {
                                let (chunks, levels) = segmenter.push(scratch);
                                for lv in levels {
                                    on_level(lv);
                                }
                                for ch in chunks {
                                    on_chunk(ch);
                                }
                            }
                        }
                    }
                };

                let err_fn = |err| {
                    eprintln!("[AudioCapture] ストリームエラー: {}", err);
                };

                let stream_res = match sample_format {
                    cpal::SampleFormat::F32 => {
                        let cb = process_f32;
                        device.build_input_stream(
                            &stream_config,
                            move |data: &[f32], _| cb(data),
                            err_fn,
                            None,
                        )
                    }
                    cpal::SampleFormat::I16 => {
                        let cb = process_f32;
                        device.build_input_stream(
                            &stream_config,
                            move |data: &[i16], _| {
                                let converted: Vec<f32> =
                                    data.iter().map(|&s| s as f32 / 32768.0).collect();
                                cb(&converted);
                            },
                            err_fn,
                            None,
                        )
                    }
                    cpal::SampleFormat::U16 => {
                        let cb = process_f32;
                        device.build_input_stream(
                            &stream_config,
                            move |data: &[u16], _| {
                                let converted: Vec<f32> = data
                                    .iter()
                                    .map(|&s| (s as f32 - 32768.0) / 32768.0)
                                    .collect();
                                cb(&converted);
                            },
                            err_fn,
                            None,
                        )
                    }
                    other => {
                        let _ = init_tx.send(Err(format!("未対応のマイク形式です: {:?}", other)));
                        return None;
                    }
                };

                let stream = match stream_res {
                    Ok(s) => s,
                    Err(e) => {
                        let _ = init_tx.send(Err(format!("マイク入力の開始に失敗しました: {}", e)));
                        return None;
                    }
                };

                if let Err(e) = stream.play() {
                    let _ = init_tx.send(Err(format!("マイク録音の再生開始に失敗しました: {}", e)));
                    return None;
                }

                let _ = init_tx.send(Ok(()));

                // 停止シグナルを待機
                let _ = stop_rx.recv();
                drop(stream);

                // 末尾バッファをフラッシュして返し、一時スクラッチバッファも確実に解放
                let drained = state.lock().ok().and_then(|mut g| {
                    g.2 = Vec::new();
                    g.1.drain()
                });
                drained
            })
            .map_err(|e| format!("音声キャプチャスレッドの起動に失敗しました: {}", e))?;

        match init_rx.recv() {
            Ok(Ok(())) => Ok(Self {
                stop_tx: Some(stop_tx),
                join: Some(join),
            }),
            Ok(Err(e)) => {
                let _ = join.join();
                Err(e)
            }
            Err(_) => {
                let _ = join.join();
                Err("音声キャプチャの初期化が中断されました".to_string())
            }
        }
    }

    /// 録音を停止し、未確定の末尾発話チャンクを返す
    pub fn stop(mut self) -> Option<AudioChunk> {
        if let Some(tx) = self.stop_tx.take() {
            let _ = tx.send(());
        }
        if let Some(j) = self.join.take() {
            return j.join().ok().flatten();
        }
        None
    }
}

impl Drop for AudioCaptureHandle {
    fn drop(&mut self) {
        if let Some(tx) = self.stop_tx.take() {
            let _ = tx.send(());
        }
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

/// 音声ファイル（WAV / MP3 / M4A / AAC / AIFF / FLAC / OGG）を純 Rust（symphonia）で
/// 16kHz モノラル Float32 のチャンク列へ逐次デコードする（CQ09: メモリ上限維持）
pub fn stream_decode_audio_file_chunks<F>(
    path: &Path,
    chunk_duration_sec: f64,
    mut on_chunk: F,
) -> Result<f64, String>
where
    F: FnMut(&[f32], f64, f64) -> Result<(), String>,
{
    let file = File::open(path).map_err(|e| format!("音声ファイルを開けません: {}", e))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());

    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }

    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| format!("対応していない音声形式または破損ファイルです: {}", e))?;

    let mut format = probed.format;
    let track = format
        .default_track()
        .ok_or_else(|| "音声トラックが見つかりません".to_string())?;
    let track_id = track.id;
    let codec_params = track.codec_params.clone();

    let mut decoder = symphonia::default::get_codecs()
        .make(&codec_params, &DecoderOptions::default())
        .map_err(|e| format!("音声デコーダを作成できません: {}", e))?;

    let chunk_target_samples = ((chunk_duration_sec.clamp(5.0, 30.0)) * WHISPER_SAMPLE_RATE as f64) as usize;
    let mut resampler: Option<StreamingResampler> = None;
    let mut sample_buf: Option<SampleBuffer<f32>> = None;
    let mut accum: Vec<f32> = Vec::with_capacity(chunk_target_samples + 4096);
    let mut scratch: Vec<f32> = Vec::with_capacity(8192);
    let mut emitted_samples: usize = 0;

    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(SymphoniaError::IoError(ref e))
                if e.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(SymphoniaError::ResetRequired) => {
                decoder.reset();
                continue;
            }
            Err(e) => {
                if emitted_samples > 0 || !accum.is_empty() {
                    break;
                }
                return Err(format!("音声パケット読み取りエラー: {}", e));
            }
        };

        if packet.track_id() != track_id {
            continue;
        }

        match decoder.decode(&packet) {
            Ok(decoded) => {
                let spec = *decoded.spec();
                let frames = decoded.frames();
                if frames == 0 {
                    continue;
                }
                if resampler.is_none() {
                    resampler = Some(StreamingResampler::new(
                        spec.rate,
                        spec.channels.count(),
                    ));
                }
                let sbuf = sample_buf.get_or_insert_with(|| {
                    SampleBuffer::<f32>::new(decoded.capacity() as u64, spec)
                });
                sbuf.copy_interleaved_ref(decoded);

                scratch.clear();
                if let Some(ref mut rs) = resampler {
                    rs.push_interleaved(sbuf.samples(), &mut scratch);
                }
                accum.extend_from_slice(&scratch);

                while accum.len() >= chunk_target_samples {
                    // 決まった長さで機械的に切ると言葉が割れるので、終わり近くの静かな所で切る
                    let frames: Vec<f32> = accum[..chunk_target_samples]
                        .chunks_exact(FRAME_SAMPLES_50MS)
                        .map(|f| compute_rms_and_peak(f).0)
                        .collect();
                    let cut = (quiet_cut_frame(&frames) * FRAME_SAMPLES_50MS).min(chunk_target_samples);
                    let chunk: Vec<f32> = accum.drain(..cut).collect();
                    let start_sec = emitted_samples as f64 / WHISPER_SAMPLE_RATE as f64;
                    emitted_samples += chunk.len();
                    let end_sec = emitted_samples as f64 / WHISPER_SAMPLE_RATE as f64;
                    on_chunk(&chunk, start_sec, end_sec)?;
                }
            }
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(e) => {
                if emitted_samples > 0 || !accum.is_empty() {
                    break;
                }
                return Err(format!("音声デコードエラー: {}", e));
            }
        }
    }

    if !accum.is_empty() {
        let tail = std::mem::take(&mut accum);
        let start_sec = emitted_samples as f64 / WHISPER_SAMPLE_RATE as f64;
        emitted_samples += tail.len();
        let end_sec = emitted_samples as f64 / WHISPER_SAMPLE_RATE as f64;
        on_chunk(&tail, start_sec, end_sec)?;
        drop(tail);
    }
    // デコード完了時に一時 PCM バッファとデコーダを即解放
    drop(accum);
    drop(scratch);
    drop(sample_buf);
    drop(resampler);
    drop(decoder);
    drop(format);

    let total_sec = emitted_samples as f64 / WHISPER_SAMPLE_RATE as f64;
    if emitted_samples == 0 {
        return Err("音声ファイルに有効な音声データが含まれていません".to_string());
    }
    Ok(total_sec)
}

/// ファイルの概算総再生時間（秒）を軽量取得（進捗バー計算用）
pub fn probe_audio_duration_sec(path: &Path) -> Option<f64> {
    let file = File::open(path).ok()?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .ok()?;
    let track = probed.format.default_track()?;
    let n_frames = track.codec_params.n_frames?;
    let sr = track.codec_params.sample_rate?;
    if sr == 0 {
        return None;
    }
    Some(n_frames as f64 / sr as f64)
}

/// 推論キューへ安全にチャンクを送るためのユーティリティ型
pub type ChunkSender = SyncSender<AudioChunk>;
