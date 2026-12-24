<p><img src="docs/images/logo/lockup-dark.svg" alt="dvdcc" height="56"></p>

# dvdcc

**DVD** の MPEG-2 映像に、**ライン 21 のクローズドキャプション**（CEA-608、CC1）を入れます。再エンコードはせず、Python だけで動き、依存ライブラリはありません。

* **Scenarist（.scc）ファイルから**：キャプション制作ツールが書くバイト列を、タイムコードのフレームからそのまま使います。
* **字幕ファイルから**（SubRip・WebVTT・ASS / SSA・テキストスクリプト。UTF-8・UTF-16・Shift_JIS）：1 つずつポップオン方式のキャプションにします。
  * 表示時刻より前に裏のメモリへ読み込み、開始時刻に表示して、終了時刻に消します。
  * 32 桁・4 行に収まるよう折り返します。
  * 読み込みが間に合わないほど長いものは、遅れて表示し、そのことを知らせます。
* **映像への書き込み**：DVD の GOP ユーザーデータ（`00 00 01 B2 'C' 'C' 01 F8`）として、1 フレームに 1 組ずつ入れます。DVD プレーヤーがライン 21 に送るのは、このデータです。

## なぜ作ったか

DVD のキャプションを読み出すツールはありますが、入れるツールはほとんどありません。ffmpeg は .scc を埋め込めません。CEA-608 を書けるオープンソースのライブラリも、H.264 や HEVC（A/53 SEI）向けで、DVD の MPEG-2 のユーザーデータには対応していません。

## インストール

```sh
pip install dvdcc
```

リリースはバージョン番号で決まります。`pyproject.toml`（と `dvdcc/__init__.py`）のバージョンがまだタグの無い番号で `main` に入ると、`.github/workflows/release.yml` がテスト・ビルド・タグ付きの GitHub リリース・PyPI 公開（trusted publishing、環境 `pypi`）まで行います。バージョンを上げた PR をマージするだけで済みます。

## 版の番号

1.0.0 の中身は 0.2.2 と同じで、変わったのは番号だけです。[oncemore](https://github.com/kajisho5/oncemore) はこれでキャプションを作っています。Python のパッケージと Rust のクレートが書くバイト列は同じです。対象は、この README に書いてある関数、コマンド、`contract/contract.json` です。これからは、それらを使う側が動かなくなる変更と、不具合の修正ではないのに同じ入力から違うバイト列ができる変更のときに、最初の数字を上げます。

## 使い方

```sh
dvdcc video.m2v captions.scc              # 映像ファイルをそのまま書き換え
dvdcc video.m2v subs.srt -o captioned.m2v --offset 01;00;00;00
dvdcc check subs.srt                      # キャプションにそのまま載らないものを字幕ごとに表示
dvdcc contract --json                     # machine-readable contract (AI Video Production OS registry)
```

ポップオンのキャプションに入るのは、キャプションの文字セットの文字で 32 文字 × 4 行までです。`dvdcc check`（`--json` も可）は、それを超える字幕をすべて挙げ、どう扱われるかを示します。キャプションを入れるときも字幕は全部送り、同じ内容を note として出します。日本語はキャプションの文字セットにないため、事前に分かります。

```text
$ dvdcc check tests/fixtures/subtitle_skill.srt
tests/fixtures/subtitle_skill.srt: cue 2 at 00:00:03.500: line 1 is 40 characters, a caption row holds 32: wrapped onto 2 rows
tests/fixtures/subtitle_skill.srt: cue 3 at 00:00:06.500: 8 character(s) have no closed-caption character and become spaces: 日本語の字幕です
tests/fixtures/subtitle_skill.srt: 2 of 4 cue(s) cannot be carried as written
```

```python
from dvdcc import captions

schedule, notes = captions.load("subs.srt")      # .scc も可。notes は載らなかったもの
frames = captions.inject_file("video.m2v", schedule)
```

そのあとは通常どおり多重化してオーサリングします。オーサリングツールで、タイトルセットにライン 21 のキャプションがあると指定してください（dvdauthor なら `<video ... caption="field1"/>`）。プレーヤーはこの指定を見てキャプションを探します。

画像スクリプトの字幕（文字ではなく画像）はキャプションに載せられるものがありません。`dvdcc check` は種類 `image` として報告し（0.2.2 から）、キャプションを入れるときも note を出します。ルビの読み（`<rt>`・`<rp>`）は、行をまたいでいても字幕の文字から除きます。

**制限**

* NTSC のみです（ライン 21 は 525 ラインの映像のものです）。
* 29.97 フレーム／秒のみです。ソフト 3:2 プルダウンのフィルム素材は、フィールドの数え方が違うため対応していません。
* フィールド 1（CC1）のみです。

## テスト

```sh
python -m unittest discover -s tests -t .
```

テストで確かめている内容は次のとおりです。

* キャプションのバイト列：パリティ、行・位置の指定コード、文字セット
* ポップオンのタイミングと Scenarist の読み込み
* 載らないものの報告：subtitle-skill が書く形の字幕ファイル（40 文字の行と日本語の行を含む）で、両方が報告されること
* ユーザーデータの並び
* ffmpeg がある場合：テスト映像に入れたキャプションを、**ffmpeg のキャプションデコーダ**（lavfi の `subcc`）が正しい時刻の文字として読み戻すこと
* dvdauthor もある場合：オーサリングしたディスクの VOB からキャプションが読め、IFO にライン 21 の印が付いていること

dvdcc は、DVD・Blu-ray オーサリングアプリ [oncemore](https://github.com/kajisho5/oncemore) の一部として作られました。

## Rust 版

`rust/` には、dvdcc を Rust で書いたもう一つの実装があります（標準ライブラリのみで、ほかのクレートは使いません）。コマンド、引数、終了コード、出力は Python 版と同じです。`tests/test_rust_parity.py` が同じ入力で両方を動かし（約 190 のケースと、シードを固定した時刻の一括検査）、書き出すファイル、標準出力、エラーメッセージがバイト単位で同じことを確かめます。

```sh
cargo build --release --manifest-path rust/Cargo.toml   # rust/target/release/dvdcc
cargo test --manifest-path rust/Cargo.toml
```

PyPI で公開しているのも oncemore が使うのも、これまでどおり Python 版です。Rust 版のクレートは公開していません。

## 支援する

dvdcc は無料で、これからも無料です。役に立ったら [GitHub Sponsors](https://github.com/sponsors/kajisho5)（このリポジトリ上部の **Sponsor** ボタン）から開発を支援できます。不具合の報告も同じくらい助かります：[Issues](https://github.com/kajisho5/dvdcc/issues)。

ロゴ・色・文章の決まりは [docs/DESIGN.md](docs/DESIGN.md)（英語）にあります。

## ライセンス

Apache License 2.0（[LICENSE](LICENSE) と [NOTICE](NOTICE) を参照）。
