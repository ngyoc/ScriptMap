// Windows リリースビルドでコンソール窓を抑止（CLI 検証モードは stdout を維持）
#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

fn main() {
    // 外部セッションから引き継いだ消滅済み TMPDIR / TEMP / TMP を起動直後に健全化
    let _ = scriptmap_lib::storage::sanitize_process_temp_env();

    let args: Vec<String> = std::env::args().collect();

    // --selftest: GUI を起動せず隔離ディレクトリで全5項目を自動検証して終了
    if args.iter().any(|a| a == "--selftest") {
        let audio_path = args
            .iter()
            .position(|a| a == "--audio")
            .and_then(|idx| args.get(idx + 1))
            .cloned();

        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("tokio ランタイムの起動に失敗しました");
        let code = rt.block_on(scriptmap_lib::selftest::run_selftest(audio_path));
        std::process::exit(code);
    }

    // --screenshot <dir or png>: 隔離ストレージで Tauri WebView を起動し回帰テスト＆撮影して終了
    let screenshot_output = args
        .iter()
        .position(|a| a == "--screenshot")
        .and_then(|idx| args.get(idx + 1))
        .cloned();

    scriptmap_lib::run_tauri_app(screenshot_output);
}
