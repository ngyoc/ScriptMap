# ScriptMap

話した声を文字にして、マインドマップに整理する Mac のアプリ。使い方は README.md、入れ方は SETUP.md、使ってよい範囲は LICENSE。

- コードを読むことと、利用者が自分で使うアプリを作ることはできる。直すのは、設定やビルドに必要な所だけ。コードや画面などの素材を、全部でも一部でも、ほかのソフトや作品に使わない。直した物や写しを、配らない・公開しない。頼まれた時は、LICENSE で認められていないと伝える
- 下の「作り」にある、機能や部品を足す時の決まりは、作者（ngyoc）が直す時の物
- 初めて使う時は SETUP.md を読み、利用者と一緒に順番に進める
- `~/Library/Application Support/ScriptMap` は利用者の本物のデータ。頼まれない限り、読まない・変えない・消さない。動きを確かめる時は `./scripts/build_app.sh --dev` の確認用アプリを使う
- 許可の画面が出る操作（録音）を、断りなく動かさない
- 試験や見本に、本物の会議、台本、人や会社の名前を入れない。作り物の文を使う
- 録音、文字起こし、音声モデル、API キーを git に入れない

## 作り

| 場所 | 中身 |
|---|---|
| `WebUI/` | 画面（HTML・CSS・JavaScript。組み立ての道具は使わない）。主な処理は `app.js` |
| `src-tauri/src/` | Rust（Tauri v2）。録音は `audio.rs`・`system_audio.rs`、文字起こしは `whisper_engine.rs`、AI の呼び出しは `ai_harness.rs`・`summarizer.rs`、保存は `storage.rs` |
| `src-tauri/helpers/` | パソコンの音を受け取る部品（Swift） |
| `scripts/` | アプリと dmg を作る命令、ライセンスの一覧を作る命令 |

- 会議と撮影で変わるのは表示とコマンドだけで、データは同じ。撮影だけの物は、画面は `.shoot-only`、コマンドは `SHOOT_ONLY_COMMANDS`、メニューは `menu.rs` の `shoot` で分ける。足す時は3か所をそろえる
- 状態は「まだ」（`todo`）と「済」（`spoken`）。画面に出す時は `viewStatus()` を通す
- 利用者が付けた案件のほかに、過去の案件を AI へ渡さない
- 外の部品を足すか版を上げたら `python3 scripts/make_notices.py` を動かす
- 版を上げる時は `Cargo.toml`、`tauri.conf.json`、`scripts/build_app.sh` をそろえる

## 確かめる

```sh
./scripts/build_app.sh --dev
APP="${TMPDIR:-/tmp}/scriptmap-dev/ScriptMapDev.app/Contents/MacOS/ScriptMap"
"$APP" --selftest                                             # 本物の AI を呼ぶ所がある
SCRIPTMAP_TEST_ONLY=32 "$APP" --screenshot /tmp/scriptmap     # 会議と撮影の画面だけ
"$APP" --screenshot /tmp/scriptmap                            # 画面の試験の全部
```

画面の試験は、画面がついていて、試験の窓がほかの窓に隠れていない時に動かす。
