#!/usr/bin/env python3
"""使っている外の部品のライセンス文を集めて THIRD_PARTY_NOTICES.txt を作る（Apple シリコンの Mac 向け）。
部品を足す・版を上げる時に、リポジトリの一番上で動かす: python3 scripts/make_notices.py"""
import json, pathlib, re, subprocess, sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
MANIFEST = str(ROOT / "src-tauri/Cargo.toml")
TARGET = "aarch64-apple-darwin"


def cargo(*args):
    return subprocess.run(["cargo", *args, "--manifest-path", MANIFEST, "--locked"],
                          check=True, capture_output=True, text=True).stdout


meta = json.loads(cargo("metadata", "--format-version", "1", "--filter-platform", TARGET))
tree = cargo("tree", "-e", "normal", "--target", TARGET, "--prefix", "none", "--format", "{p}")
used = {tuple(l.split()[:2]) for l in tree.splitlines() if l.strip()}
pkgs = sorted((p for p in meta["packages"]
               if (p["name"], "v" + p["version"]) in used and p["name"] != "scriptmap"),
              key=lambda p: (p["name"], p["version"]))
NAMES = re.compile(r"^(licen[cs]e|copying|notice|copyright|unlicense)", re.I)

texts, missing = {}, []
for p in pkgs:
    folder = pathlib.Path(p["manifest_path"]).parent
    label = f'{p["name"]} {p["version"]}'
    files = [f for f in sorted(folder.iterdir()) if f.is_file() and NAMES.match(f.name)]
    for extra in ("LICENSES", "whisper.cpp"):
        d = folder / extra
        if d.is_dir():
            files += [f for f in sorted(d.iterdir()) if f.is_file() and (extra == "LICENSES" or NAMES.match(f.name))]
    if not files:
        missing.append(p)
    for f in files:
        body = f.read_text("utf8", "replace").replace("\r\n", "\n").strip()
        name = label + ("（中の whisper.cpp / ggml）" if f.parent.name == "whisper.cpp" else "")
        texts.setdefault(body, [])
        if name not in texts[body]:
            texts[body].append(name)

vendor = (ROOT / "WebUI/vendor/JSZIP-LICENSE.txt").read_text("utf8").strip()
line = "=" * 72
out = ["ScriptMap が使っている外の部品とライセンス", "",
       "部品はどれも変更していません。Rust の部品のソースは https://crates.io/crates/<名前>/<版> にあります。",
       "どの部品にも、それぞれのライセンスが適用されます。ScriptMap の利用条件（LICENSE）の制限はかかりません。",
       "MPL-2.0 の部品のソースは、下の「MPL-2.0 の部品のソース」の場所から、無料で手に入ります。",
       "音声モデルは入っていません。アプリの中で選んだ時に、利用者の Mac へ直接ダウンロードします。", "",
       "一覧", "-" * 72]
out += [f'{p["name"]} {p["version"]}  {p["license"] or "不明"}' for p in pkgs]
out += ["whisper.cpp / ggml（whisper-rs-sys の中）  MIT", "JSZip 3.10.2（pako を含む）  MIT", "Rust の標準ライブラリ  MIT OR Apache-2.0  https://github.com/rust-lang/rust", ""]
out += ["MPL-2.0 の部品のソース（変更していません。MPL-2.0 の条件で使えます）", "-" * 72]
out += [f'{p["name"]} {p["version"]}  https://crates.io/api/v1/crates/{p["name"]}/{p["version"]}/download'
        for p in pkgs if "MPL-2.0" in (p["license"] or "")] + [""]
if missing:
    out += ["ライセンスの文が配布物に入っていない部品と、その文のある場所（この文書の中）", "-" * 72]
    for p in missing:
        lic = p["license"]
        where = ("「cssparser」の MPL-2.0 の文" if lic == "MPL-2.0" else
                 "「alloc-no-stdlib」の BSD-3-Clause の文（同じ作者・同じリポジトリ）" if p["name"] == "alloc-stdlib" else
                 "「dasp」の MIT の文" if p["name"].startswith("dasp") else
                 "「objc2」の MIT の文" if (p["repository"] or "").rstrip("/").endswith("objc2") else None)
        if where is None:
            sys.exit(f'ライセンスの文が見つからない部品: {p["name"]} {p["version"]} {lic}')
        out += [f'{p["name"]} {p["version"]}  {lic}  → {where}  {p["repository"] or ""}']
    out += [""]
for f in sorted((ROOT / "scripts/licenses").glob("*-MIT.txt")):
    texts.setdefault(f.read_text("utf8").strip(), []).append(f.name.removesuffix("-MIT.txt"))
for body, names in sorted(texts.items(), key=lambda kv: kv[1][0]):
    out += [line, "対象: " + "、".join(names), line, body, ""]
out += [line, "対象: JSZip 3.10.2（pako を含む）", line, vendor, ""]
(ROOT / "THIRD_PARTY_NOTICES.txt").write_text("\n".join(out), "utf8")
print(f"部品 {len(pkgs)} 件、ライセンス文 {len(texts)} 種類", file=sys.stderr)
