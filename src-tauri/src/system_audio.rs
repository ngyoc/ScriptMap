// クロスプラットフォーム システム音声（相手 PC 音：Zoom / Meet / Teams 等）独立キャプチャ
// - macOS: macOS 14.2+ CoreAudio Process Tap ヘルパー（ScriptMapAudioTap・自プロセス音除外）優先、
//          利用不可時は仮想ループバックデバイス（BlackHole / Loopback 等）を自動フォールバック検出
// - Windows: cpal / WASAPI デフォルト出力デバイスのループバック入力ストリームで直接取得
// - 権限未許可や取得不可時は安全にエラーを返し、呼び出し元でマイク側のみの録音を止めず継続させる

use crate::audio::{AudioChunk, AudioLevelFrame, ChannelGate, SpeechChunkSegmenter};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};

/// 相手側の取り込みを始めるときの指定
#[derive(Clone)]
pub struct SystemAudioOptions {
    pub threshold: f32,
    pub silence_sec: f64,
    pub max_chunk_sec: f64,
    /// 相手側のミュート状態
    pub gate: Arc<ChannelGate>,
    /// true になったら許可待ちをやめる（録音の停止時）
    pub cancel: Arc<AtomicBool>,
    /// 取り込みヘルパーの場所。None ならアプリに同梱の物を使う（自動テストでは偽物を渡す）
    pub helper_override: Option<std::path::PathBuf>,
}

/// macOS の許可ダイアログに答えるまで待つ上限
#[cfg(target_os = "macos")]
const PERMISSION_WAIT: std::time::Duration = std::time::Duration::from_secs(120);
/// これを過ぎても始まらないときは「許可の確認待ち」として知らせる
#[cfg(target_os = "macos")]
const PERMISSION_NOTICE_AFTER: std::time::Duration = std::time::Duration::from_millis(2600);

#[derive(Debug, Clone)]
pub struct SystemAudioUnavailable {
    pub reason: String,
    pub needs_permission: bool,
}

pub struct SystemAudioCaptureHandle {
    stop_tx: Option<mpsc::Sender<()>>,
    join: Option<std::thread::JoinHandle<Option<AudioChunk>>>,
    pub backend_label: String,
}

impl SystemAudioCaptureHandle {
    /// システム音声（相手チャンネル）の独立キャプチャを開始する
    /// 許可ダイアログに答えるまで戻らないことがあるので、録音とは別のスレッドから呼ぶ
    pub fn start<FWaiting, FLevel, FChunk>(
        opts: SystemAudioOptions,
        on_waiting: FWaiting,
        on_level: FLevel,
        on_chunk: FChunk,
    ) -> Result<Self, SystemAudioUnavailable>
    where
        FWaiting: Fn(),
        FLevel: Fn(AudioLevelFrame) + Send + Sync + 'static,
        FChunk: Fn(AudioChunk) + Send + Sync + 'static,
    {
        #[cfg(target_os = "macos")]
        {
            return start_macos_system_audio(opts, on_waiting, on_level, on_chunk);
        }

        #[cfg(target_os = "windows")]
        {
            let _ = on_waiting;
            return start_windows_wasapi_loopback(opts, on_level, on_chunk);
        }

        #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
        {
            let _ = (opts, on_waiting, on_level, on_chunk);
            Err(SystemAudioUnavailable {
                reason: "この OS ではシステム音声の自動取得に未対応です（マイク録音のみ継続します）".to_string(),
                needs_permission: false,
            })
        }
    }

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

impl Drop for SystemAudioCaptureHandle {
    fn drop(&mut self) {
        if let Some(tx) = self.stop_tx.take() {
            let _ = tx.send(());
        }
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

/// macOS: システム音声収録設定画面を開く（権限案内用）
pub fn open_system_audio_privacy_settings() -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_AudioCapture")
            .spawn()
            .map_err(|e| format!("システム設定を開けませんでした: {}", e))?;
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    {
        Ok(())
    }
}

#[cfg(target_os = "macos")]
fn find_macos_tap_helper() -> Option<std::path::PathBuf> {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let cand = dir.join("ScriptMapAudioTap");
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn detect_virtual_loopback_input_uid() -> Option<String> {
    let devices = crate::audio::list_input_devices();
    let keywords = [
        "blackhole",
        "loopback",
        "background music",
        "soundflower",
        "vb-cable",
        "zoomaudiodevice",
        "existential audio",
    ];
    for dev in devices {
        let low = dev.name.to_lowercase();
        if keywords.iter().any(|k| low.contains(k)) {
            return Some(dev.uid);
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn start_macos_system_audio<FWaiting, FLevel, FChunk>(
    opts: SystemAudioOptions,
    on_waiting: FWaiting,
    on_level: FLevel,
    on_chunk: FChunk,
) -> Result<SystemAudioCaptureHandle, SystemAudioUnavailable>
where
    FWaiting: Fn(),
    FLevel: Fn(AudioLevelFrame) + Send + Sync + 'static,
    FChunk: Fn(AudioChunk) + Send + Sync + 'static,
{
    use std::io::{BufRead, BufReader, Read};
    use std::process::{Command, Stdio};
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    // 1. まず macOS 14.2+ ネイティブ CoreAudio Process Tap ヘルパーを試行
    if let Some(helper_path) = opts.helper_override.clone().or_else(find_macos_tap_helper) {
        let my_pid = std::process::id().to_string();
        let spawn_res = Command::new(&helper_path)
            .args(["--exclude-pid", &my_pid])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn();

        if let Ok(mut child) = spawn_res {
            let stderr = child.stderr.take();
            let stdout = child.stdout.take();

            let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();
            if let Some(err_stream) = stderr {
                std::thread::Builder::new()
                    .name("scriptmap-tap-stderr".to_string())
                    .spawn(move || {
                        let reader = BufReader::new(err_stream);
                        for line_res in reader.lines() {
                            let Ok(line) = line_res else { break };
                            let trimmed = line.trim();
                            if trimmed == "READY" {
                                let _ = ready_tx.send(Ok(()));
                                break;
                            } else if let Some(rest) = trimmed.strip_prefix("ERROR:") {
                                let _ = ready_tx.send(Err(rest.to_string()));
                                break;
                            }
                        }
                    })
                    .ok();
            }

            // 初回は macOS の許可ダイアログに答えるまで READY が来ない。
            // マイクの録音は先に始まっているので、答えが出るまでここで待ち、許可されたら途中からつなぐ
            let wait_started = Instant::now();
            let mut waiting_notified = false;
            let ready = loop {
                match ready_rx.recv_timeout(Duration::from_millis(150)) {
                    Ok(res) => break Ok(res),
                    Err(mpsc::RecvTimeoutError::Disconnected) => break Err(()),
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        if opts.cancel.load(Ordering::SeqCst) {
                            let _ = child.kill();
                            let _ = child.wait();
                            return Err(SystemAudioUnavailable {
                                reason: "CANCELLED".to_string(),
                                needs_permission: false,
                            });
                        }
                        if !waiting_notified && wait_started.elapsed() >= PERMISSION_NOTICE_AFTER {
                            waiting_notified = true;
                            on_waiting();
                        }
                        if wait_started.elapsed() >= PERMISSION_WAIT {
                            break Err(());
                        }
                    }
                }
            };

            match ready {
                Ok(Ok(())) => {
                    if let Some(mut out_stream) = stdout {
                        let (stop_tx, stop_rx) = mpsc::channel::<()>();
                        let child_arc = Arc::new(Mutex::new(Some(child)));
                        let child_for_stop = Arc::clone(&child_arc);

                        // 停止シグナル監視スレッド：停止時にヘルパーを確実に終了させる
                        std::thread::Builder::new()
                            .name("scriptmap-tap-stopper".to_string())
                            .spawn(move || {
                                let _ = stop_rx.recv();
                                if let Ok(mut guard) = child_for_stop.lock() {
                                    if let Some(mut ch) = guard.take() {
                                        let _ = ch.kill();
                                        let _ = ch.wait();
                                    }
                                }
                            })
                            .ok();

                        let join = std::thread::Builder::new()
                            .name("scriptmap-sysaudio-reader".to_string())
                            .spawn(move || {
                                let mut segmenter = SpeechChunkSegmenter::new(
                                    (opts.threshold * 0.85).max(0.004),
                                    opts.silence_sec,
                                    opts.max_chunk_sec,
                                )
                                .with_gate(Some(Arc::clone(&opts.gate)));
                                let mut byte_buf = [0u8; 3200]; // 800 samples (50ms) * 4 bytes
                                let mut leftover = Vec::<u8>::new();
                                let mut float_buf = Vec::<f32>::with_capacity(1024);

                                loop {
                                    match out_stream.read(&mut byte_buf) {
                                        Ok(0) => break,
                                        Ok(n) => {
                                            leftover.extend_from_slice(&byte_buf[..n]);
                                            let aligned = (leftover.len() / 4) * 4;
                                            if aligned > 0 {
                                                float_buf.clear();
                                                for chunk in leftover[..aligned].chunks_exact(4) {
                                                    let s = f32::from_le_bytes([
                                                        chunk[0], chunk[1], chunk[2], chunk[3],
                                                    ]);
                                                    float_buf.push(if s.is_finite() { s } else { 0.0 });
                                                }
                                                leftover.drain(..aligned);
                                                let (chunks, levels) = segmenter.push(&float_buf);
                                                for lv in levels {
                                                    on_level(lv);
                                                }
                                                for ch in chunks {
                                                    on_chunk(ch);
                                                }
                                            }
                                        }
                                        Err(_) => break,
                                    }
                                }
                                if let Ok(mut guard) = child_arc.lock() {
                                    if let Some(mut ch) = guard.take() {
                                        let _ = ch.kill();
                                        let _ = ch.wait();
                                    }
                                }
                                drop(leftover);
                                drop(float_buf);
                                segmenter.drain()
                            })
                            .map_err(|e| SystemAudioUnavailable {
                                reason: format!("システム音声リーダースレッドの起動失敗: {}", e),
                                needs_permission: false,
                            })?;

                        return Ok(SystemAudioCaptureHandle {
                            stop_tx: Some(stop_tx),
                            join: Some(join),
                            backend_label: "macOS システム音声タップ".to_string(),
                        });
                    }
                }
                Ok(Err(err_code)) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    // 権限未許可時はフォールバックの仮想ループバックも一応確認
                    if let Some(v_uid) = detect_virtual_loopback_input_uid() {
                        if let Ok(handle) = start_cpal_loopback_fallback(
                            v_uid,
                            &opts,
                            on_level,
                            on_chunk,
                        ) {
                            return Ok(handle);
                        }
                    }
                    let needs_perm = err_code.contains("PERMISSION") || err_code.contains("TAP_FAILED");
                    return Err(SystemAudioUnavailable {
                        reason: if needs_perm {
                            "通話相手の音を録るには、macOS の「システムオーディオ録音」の許可が必要です。いまはマイクだけ録音しています".to_string()
                        } else {
                            format!("通話相手の音を取り込めませんでした（{}）。いまはマイクだけ録音しています", err_code)
                        },
                        needs_permission: needs_perm,
                    });
                }
                Err(_) => {
                    let _ = child.kill();
                    let _ = child.wait();
                }
            }
        }
    }

    // 2. フォールバック：仮想ループバックデバイス（BlackHole / Loopback 等）が導入済みなら自動利用
    if let Some(v_uid) = detect_virtual_loopback_input_uid() {
        if let Ok(handle) = start_cpal_loopback_fallback(
            v_uid,
            &opts,
            on_level,
            on_chunk,
        ) {
            return Ok(handle);
        }
    }

    Err(SystemAudioUnavailable {
        reason: "通話相手の音を取り込めていません。いまはマイクだけ録音しています".to_string(),
        needs_permission: true,
    })
}

#[cfg(target_os = "macos")]
fn start_cpal_loopback_fallback<FLevel, FChunk>(
    device_uid: String,
    opts: &SystemAudioOptions,
    on_level: FLevel,
    on_chunk: FChunk,
) -> Result<SystemAudioCaptureHandle, String>
where
    FLevel: Fn(AudioLevelFrame) + Send + Sync + 'static,
    FChunk: Fn(AudioChunk) + Send + Sync + 'static,
{
    let label = format!("仮想ループバック ({})", device_uid);
    let cap = crate::audio::AudioCaptureHandle::start(
        Some(device_uid),
        (opts.threshold * 0.85).max(0.004),
        opts.silence_sec,
        opts.max_chunk_sec,
        Some(Arc::clone(&opts.gate)),
        on_level,
        on_chunk,
    )?;
    let (stop_tx, stop_rx) = mpsc::channel::<()>();
    let join = std::thread::Builder::new()
        .name("scriptmap-loopback-bridge".to_string())
        .spawn(move || {
            let _ = stop_rx.recv();
            cap.stop()
        })
        .map_err(|e| e.to_string())?;
    Ok(SystemAudioCaptureHandle {
        stop_tx: Some(stop_tx),
        join: Some(join),
        backend_label: label,
    })
}

/// Windows: WASAPI デフォルト出力デバイスを入力ループバックストリームとして開く標準手法
#[cfg(target_os = "windows")]
fn start_windows_wasapi_loopback<FLevel, FChunk>(
    opts: SystemAudioOptions,
    on_level: FLevel,
    on_chunk: FChunk,
) -> Result<SystemAudioCaptureHandle, SystemAudioUnavailable>
where
    FLevel: Fn(AudioLevelFrame) + Send + Sync + 'static,
    FChunk: Fn(AudioChunk) + Send + Sync + 'static,
{
    use crate::audio::StreamingResampler;
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use std::sync::Mutex;

    let (init_tx, init_rx) = mpsc::channel::<Result<String, String>>();
    let (stop_tx, stop_rx) = mpsc::channel::<()>();

    let join = std::thread::Builder::new()
        .name("scriptmap-wasapi-loopback".to_string())
        .spawn(move || {
            let host = cpal::default_host();
            let Some(device) = host.default_output_device() else {
                let _ = init_tx.send(Err("既定のスピーカー出力デバイスが見つかりません".to_string()));
                return None;
            };
            let dev_name = device.name().unwrap_or_else(|_| "既定スピーカー".to_string());
            let default_cfg = match device.default_output_config() {
                Ok(c) => c,
                Err(e) => {
                    let _ = init_tx.send(Err(format!("出力デバイス設定の取得に失敗: {}", e)));
                    return None;
                }
            };

            let sample_rate = default_cfg.sample_rate().0;
            let channels = default_cfg.channels() as usize;
            let sample_format = default_cfg.sample_format();
            let stream_config: cpal::StreamConfig = default_cfg.into();

            let state = Arc::new(Mutex::new((
                StreamingResampler::new(sample_rate, channels),
                SpeechChunkSegmenter::new((opts.threshold * 0.85).max(0.004), opts.silence_sec, opts.max_chunk_sec)
                    .with_gate(Some(Arc::clone(&opts.gate))),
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
                eprintln!("[WasapiLoopback] ストリームエラー: {}", err);
            };

            // WASAPI では出力デバイスに対して build_input_stream を呼ぶことでループバック録音となる
            let stream_res = match sample_format {
                cpal::SampleFormat::F32 => {
                    let cb = process_f32;
                    device.build_input_stream(&stream_config, move |data: &[f32], _| cb(data), err_fn, None)
                }
                cpal::SampleFormat::I16 => {
                    let cb = process_f32;
                    device.build_input_stream(
                        &stream_config,
                        move |data: &[i16], _| {
                            let converted: Vec<f32> = data.iter().map(|&s| s as f32 / 32768.0).collect();
                            cb(&converted);
                        },
                        err_fn,
                        None,
                    )
                }
                other => {
                    let _ = init_tx.send(Err(format!("未対応の WASAPI ループバック形式: {:?}", other)));
                    return None;
                }
            };

            let stream = match stream_res {
                Ok(s) => s,
                Err(e) => {
                    let _ = init_tx.send(Err(format!("WASAPI ループバック開始失敗: {}", e)));
                    return None;
                }
            };

            if let Err(e) = stream.play() {
                let _ = init_tx.send(Err(format!("WASAPI ループバック再生失敗: {}", e)));
                return None;
            }

            let _ = init_tx.send(Ok(format!("WASAPI ループバック ({})", dev_name)));
            let _ = stop_rx.recv();
            drop(stream);

            state.lock().ok().and_then(|mut g| {
                g.2 = Vec::new();
                g.1.drain()
            })
        })
        .map_err(|e| SystemAudioUnavailable {
            reason: format!("WASAPI スレッド起動失敗: {}", e),
            needs_permission: false,
        })?;

    match init_rx.recv() {
        Ok(Ok(label)) => Ok(SystemAudioCaptureHandle {
            stop_tx: Some(stop_tx),
            join: Some(join),
            backend_label: label,
        }),
        Ok(Err(e)) => {
            let _ = join.join();
            Err(SystemAudioUnavailable {
                reason: e,
                needs_permission: false,
            })
        }
        Err(_) => {
            let _ = join.join();
            Err(SystemAudioUnavailable {
                reason: "WASAPI ループバックの初期化が中断されました".to_string(),
                needs_permission: false,
            })
        }
    }
}
