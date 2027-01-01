# ScriptMap

**ScriptMap is a macOS app that transcribes speech on your Mac and turns it into a mind map as you talk.**
Use it in meetings to fill in an agenda and get minutes, or on a video shoot to track which parts of the script have been covered.
The app and its documentation are in Japanese. Apple silicon, macOS 14.2 or later.
Free to use, for personal or work purposes. The code is source-available: you may read it and build the app for your own use, but reuse and redistribution are not permitted. See [LICENSE](LICENSE).

---

話した声をその場で文字にして、マインドマップに整理する Mac のアプリです。会議の記録と、台本のある動画の撮影に使います。

[ダウンロード](https://github.com/ngyoc/ScriptMap/releases/latest) ／ Apple シリコンの Mac、macOS 14.2 以降 ／ 初めて開く時は [この手順](docs/INSTALL.md) が要ります

## 使い方の動画

| 会議で使う | 撮影で使う |
|---|---|
| [![会議の動画を見る](docs/images/video_meeting.jpg)](https://ngyoc.github.io/ScriptMap/#meeting) | [![撮影の動画を見る](docs/images/video_shoot.jpg)](https://ngyoc.github.io/ScriptMap/#shoot) |
| ビデオ通話や打ち合わせで、メモを取りきれない時に。話した内容が議題の枝に入り、終わると議事録になる | 台本のある動画を撮る時に。話した話題に印が付き、言い忘れにその場で気づける |
| **[動画を見る（2分43秒）](https://ngyoc.github.io/ScriptMap/#meeting)** | **[動画を見る（1分41秒）](https://ngyoc.github.io/ScriptMap/#shoot)** |

[会議と撮影を続けて見る（4分02秒）](https://ngyoc.github.io/ScriptMap/#full)。どれも音が出ます。字幕も付けられます。

動画に出てくる会社・人・商品・数字は、すべて作り物です。声は Qwen3-TTS で作った合成音声で、実在の人の声ではありません。画面は ScriptMap 3.3.0 を実際に動かして録り、作った音声を、マイクと通話の音の代わりにアプリへ直接入れました。待ち時間を縮めた所には「早送り」と出ます。

画面の上にある「会議／撮影」で、使い方を切り替えます。

## 会議で使う

![会議の画面。左に文字起こし、中央に議題のマップ、右に AI への相談](docs/images/meeting.png)

Zoom などのオンライン会議や、対面の打ち合わせで、話を聞きながらメモを取りきれない人向けです。会議に録音用のボットは入れません。

1. **始める前**: 「前提」に、話す人、議題、よく出る名前を書いておく。議題は枝として並べておける。「録る音」は、オンライン会議なら「通話相手も」、対面なら「マイクだけ」
2. **会議中**: 「録音」を押す。発言が文字になり、「自動配置」を入れておくと、AI が内容を議題の枝へ振り分ける。まだ話していない議題は点線で残る
3. **終わった後**: 録音を止めると、AI が決まったこと、宿題、持ち越しを議事録にまとめる。違う所はその場で直せる

**録音する時は、始める前に相手に伝えてください。**

## 撮影で使う

![撮影の画面。左から台本、文字起こし、話題のマップ。話し終えた話題には済の印](docs/images/shoot.png)

トークや対談の動画を撮っていて、台本のどこまで話したか、何を言い忘れたかを、その場で知りたい人向けです。

1. **始める前**: 台本を貼り付けて、話題ごとのマップにする
2. **撮影中**: 「録音」を押す。話した内容に近い話題に「済」が付く。印は手でも付けられる。演者に見せるカンペは別の窓で開く（⌥⌘P）
3. **終わった後**: 印が付いていない話題を見て、撮り足すか決める。文字起こしはテキストか SRT 字幕で書き出せる

## 必要な物

| 物 | 説明 |
|---|---|
| Mac | Apple シリコン（M1 以降）、macOS 14.2 以降。Intel の Mac では動かない |
| 音声モデル | 初めて録音する時に、574 MB のモデルを Hugging Face から自動で取る。画面から 57 MB〜1.54 GB の5種類に替えられる。アプリの画面では、取り終えた後に 547 MB と出るが、数え方が違うだけで同じファイル |
| AI（使う時だけ） | `claude`（Claude Code）か `codex`（Codex CLI）のコマンドと、それぞれの契約。Anthropic・OpenAI・Gemini の API キーでもよい |

AI が無くても、録音、文字起こし、撮影の「済」の印、手でのマップ作り、カンペ、書き出しは使えます。自動配置、議事録、文の整理、AI への相談には AI が要ります。

## 外に送られる物

- **音声は送りません。** 文字起こしは Mac の中で動き、録音した音はファイルにも残しません
- **AI を使うと、文字にした発言やマップの内容が、その AI の会社へ送られます**
  - 議事録: 会議で録音を止めると**自動で送ります**。送りたくない時は、先に設定の「AI・URLと要約」で「AI 要約機能を有効にする」をオフにする
  - 自動配置と文の整理: 入れている間に送る。初めはどちらもオフ
  - AI への相談と AI 要約: 使った時に送る。相談では、マップ、台本、最近の発言、付けた資料も一緒に送る
- AI の選び方が「自動選択」だと、初めの AI で失敗した時に、使える次の AI（別の会社のこともある）へ送ります。1つに決めたい時は、設定で選んでください
- 相談に URL を貼ると、許可を聞いてからそのページを読みに行きます
- 音声モデルを取る時は、Hugging Face につなぎます
- API キーを使う時は、設定のファイルに暗号化せずに保存します

マップと文字起こしは `~/Library/Application Support/ScriptMap` に保存します。

## 自分で作る

自分で使うために、このコードからアプリを作れます。作ったアプリや直したコードを、人に配ることはできません（[使ってよい範囲](#使ってよい範囲)）。

Xcode のコマンドラインツール、Rust、CMake が要ります。

```sh
git clone https://github.com/ngyoc/ScriptMap.git
cd ScriptMap
./scripts/build_app.sh      # dist/ScriptMap.app ができる
```

詳しくは [SETUP.md](SETUP.md)。Claude Code などの AI に「SETUP.md を読んで設定して」と頼むこともできます。

## 未確認のこと

- Windows: コードに対応の部分はあるが、ビルドも動作も確かめていない
- macOS 27 より前の macOS での動作
- ほかの Mac にダウンロードして、初めて開くところ
- Xcode 本体なし（コマンドラインツールだけ）でのビルド
- 実際の会議を、録音から議事録まで通した確認。議事録は、作り物の会話で確かめた
- 文字起こしと AI のまとめは間違えることがある。数字、名前、期限は元の発言で確かめてください

## 使ってよい範囲

アプリは、個人でも仕事でも無料で使えます。コードは、読むことと、自分で使うアプリを作ることができます。

コードや画面などの素材を、全部でも一部でも、ほかのソフトや作品に使うことは認めていません。直した物や写しを、配る、売る、公開することもできません。人に勧める時は、このページを案内してください。

正式な条件は [LICENSE](LICENSE) にあります。外部の部品には、それぞれのライセンスが適用されます。

## 外部の部品

[Tauri](https://tauri.app)、[whisper.cpp](https://github.com/ggml-org/whisper.cpp)、[Symphonia](https://github.com/pdeljanov/Symphonia)、[JSZip](https://stuk.github.io/jszip/) などを使っています。全部の一覧とライセンスは [THIRD_PARTY_NOTICES.txt](THIRD_PARTY_NOTICES.txt) にあります。

Zoom、XMind、Claude、Codex などの名前は、各社の製品を指すために使っています。このアプリは、各社とは関係のない個人の制作物です。
