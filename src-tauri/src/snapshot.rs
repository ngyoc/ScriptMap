// WebView スナップショット撮影（macOS WKWebView.takeSnapshot + クロスプラットフォーム対応）

use std::path::Path;
use tauri::WebviewWindow;

#[derive(Debug, Clone, Copy)]
pub struct SnapshotRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// 自動テスト専用：ほかの窓の裏や画面ロック中でも、描画と時計が間引かれないようにする。ふだんの起動では呼ばない
#[cfg(target_os = "macos")]
pub fn keep_webview_awake_for_test(window: &WebviewWindow) {
    use objc2::runtime::{AnyObject, NSObjectProtocol};
    use objc2::{msg_send, sel};
    let _ = window.with_webview(|platform_wv| unsafe {
        let wk = platform_wv.inner() as *const objc2_web_kit::WKWebView;
        if wk.is_null() {
            return;
        }
        let wk = &*wk;
        if wk.respondsToSelector(sel!(_setWindowOcclusionDetectionEnabled:)) {
            let _: () = msg_send![wk, _setWindowOcclusionDetectionEnabled: false];
        }
        let conf: *mut AnyObject = msg_send![wk, configuration];
        let prefs: *mut AnyObject = msg_send![conf, preferences];
        if msg_send![prefs, respondsToSelector: sel!(_setHiddenPageDOMTimerThrottlingEnabled:)] {
            let _: () = msg_send![prefs, _setHiddenPageDOMTimerThrottlingEnabled: false];
        }
        if msg_send![prefs, respondsToSelector: sel!(_setPageVisibilityBasedProcessSuppressionEnabled:)] {
            let _: () = msg_send![prefs, _setPageVisibilityBasedProcessSuppressionEnabled: false];
        }
    });
}

#[cfg(not(target_os = "macos"))]
pub fn keep_webview_awake_for_test(_window: &WebviewWindow) {}

/// WebView の PNG バイト列を取得する（macOS: WKWebView.takeSnapshotWithConfiguration を使用し画面収録権限不要）
#[cfg(target_os = "macos")]
pub async fn capture_webview_png(
    window: &WebviewWindow,
    rect: Option<SnapshotRect>,
) -> Result<Vec<u8>, String> {
    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep, NSImage};
    use objc2_foundation::{NSDictionary, NSError, NSNumber, NSPoint, NSRect, NSSize};
    use objc2_web_kit::{WKSnapshotConfiguration, WKWebView};
    use std::sync::{Arc, Mutex};
    use tokio::sync::oneshot;

    let (tx, rx) = oneshot::channel::<Result<Vec<u8>, String>>();
    let tx_box = Arc::new(Mutex::new(Some(tx)));

    let win = window.clone();
    window
        .run_on_main_thread(move || {
            let tx_box_inner = Arc::clone(&tx_box);
            let res = win.with_webview(move |platform_wv| unsafe {
                let wk_ptr = platform_wv.inner() as *const WKWebView;
                if wk_ptr.is_null() {
                    if let Some(tx) = tx_box_inner.lock().unwrap().take() {
                        let _ = tx.send(Err("WKWebView ポインタが取得できませんでした".to_string()));
                    }
                    return;
                }
                let wk: &WKWebView = &*wk_ptr;
                let mtm = objc2::MainThreadMarker::new_unchecked();
                let cfg = WKSnapshotConfiguration::new(mtm);
                if let Some(r) = rect {
                    if r.width > 10.0 && r.height > 10.0 {
                        cfg.setRect(NSRect::new(
                            NSPoint::new(r.x, r.y),
                            NSSize::new(r.width, r.height),
                        ));
                        let width_num = NSNumber::new_f64(r.width * 2.0);
                        cfg.setSnapshotWidth(Some(&width_num));
                    }
                }

                let tx_cb = Arc::clone(&tx_box_inner);
                let handler = RcBlock::new(move |image: *mut NSImage, error: *mut NSError| {
                    let result = if !error.is_null() {
                        let err_ref = &*error;
                        Err(format!("スナップショット撮影失敗: {:?}", err_ref))
                    } else if image.is_null() {
                        Err("スナップショット画像が空でした".to_string())
                    } else {
                        let img_ref: &NSImage = &*image;
                        match img_ref.TIFFRepresentation() {
                            Some(tiff_data) => {
                                let rep: Option<Retained<NSBitmapImageRep>> =
                                    NSBitmapImageRep::imageRepWithData(&tiff_data);
                                match rep {
                                    Some(bmp) => {
                                        let props = NSDictionary::new();
                                        match bmp.representationUsingType_properties(
                                            NSBitmapImageFileType::PNG,
                                            &props,
                                        ) {
                                            Some(png_data) => {
                                                let bytes = png_data.to_vec();
                                                Ok(bytes)
                                            }
                                            None => Err("PNG 変換に失敗しました".to_string()),
                                        }
                                    }
                                    None => Err("NSBitmapImageRep 生成に失敗しました".to_string()),
                                }
                            }
                            None => Err("TIFF 表現の取得に失敗しました".to_string()),
                        }
                    };
                    if let Some(tx) = tx_cb.lock().unwrap().take() {
                        let _ = tx.send(result);
                    }
                });

                wk.takeSnapshotWithConfiguration_completionHandler(Some(&cfg), &handler);
            });

            if let Err(e) = res {
                if let Some(tx) = tx_box.lock().unwrap().take() {
                    let _ = tx.send(Err(format!("with_webview 失敗: {}", e)));
                }
            }
        })
        .map_err(|e| format!("メインスレッド実行エラー: {}", e))?;

    tokio::time::timeout(std::time::Duration::from_secs(15), rx)
        .await
        .map_err(|_| "スナップショット撮影がタイムアウトしました".to_string())?
        .map_err(|_| "スナップショット結果の受信がキャンセルされました".to_string())?
}

#[cfg(not(target_os = "macos"))]
pub async fn capture_webview_png(
    _window: &WebviewWindow,
    _rect: Option<SnapshotRect>,
) -> Result<Vec<u8>, String> {
    Err("このプラットフォームではネイティブスナップショットは未対応です（SVG/ブラウザPNG書出を利用します）".to_string())
}

/// WebView のスナップショットを PNG ファイルとして保存する
pub async fn save_webview_snapshot(
    window: &WebviewWindow,
    out_path: &Path,
    rect: Option<SnapshotRect>,
) -> Result<(), String> {
    let png = capture_webview_png(window, rect).await?;
    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("出力先フォルダの作成に失敗しました: {}", e))?;
    }
    crate::storage::atomic_write(out_path, &png)
        .map_err(|e| format!("PNG の保存に失敗しました: {}", e))?;
    Ok(())
}
