# CLAUDE.md

見積書・請求書を作成して PDF 出力する macOS デスクトップアプリ（Rust）。利用者は個人事業主（業務委託）で、主な取引先へ毎月請求書を出す。

- リポジトリ: https://github.com/YAMADA446/estimate-invoice-app （既定ブランチ `master`）
- 使い方・セットアップは README.md を参照
- 開発マシン固有の注意（アカウント、ツールのパスなど）は `CLAUDE.local.md`（Git 管理外）に書く

## 要件（初回依頼時の決定事項）

- 言語は Rust。Mac で起動するアプリ（`make app` で `.app` バンドルを作る）
- DB などのミドルウェアは Docker で動かす → PostgreSQL 16（`docker-compose.yml`、`127.0.0.1:55432`）
- 帳票の基準フォーマットは、利用者が実際に使っていた見積書・請求書の PDF。実データを含むため `docs/reference/`（Git 管理外）に置き、レイアウトを変えるときはこれと見比べる

## 構成と技術選定

| パス | 内容 |
| --- | --- |
| `src/model.rs` | ドメインモデル、税計算（`Totals`）、採番、書式。単体テストもここ |
| `src/db.rs` | 同期 `postgres` クライアント。起動時に `migrations/001_init.sql` を `batch_execute`（冪等） |
| `src/pdf.rs` | krilla による PDF 描画。座標は pt・左上原点、A4（595.28×841.89） |
| `src/app.rs` | egui の GUI（タブ: 見積書 / 請求書 / 取引先 / 発行者設定） |
| `src/main.rs` | フォント設定、起動。`--render-samples DIR` で DB なしのサンプル PDF 出力 |

- GUI は egui/eframe **0.38**。この版では `eframe::App` の必須メソッドが `fn ui(&mut self, ui: &mut egui::Ui, frame)`、パネルは `egui::Panel::left/top(..)`、`.default_size()`、`CentralPanel::default().show(ui, ..)` の形。古い記事の `update(ctx, ..)` / `SidePanel` は使えない。API が不明なときは `~/.cargo/registry/src/*/egui-0.38.0` のソースを確認する
- PDF は krilla 0.8（TTC や CFF のフォントを扱え、サブセット埋め込みできる）。フォントは `/System/Library/Fonts/ヒラギノ角ゴシック W3/W6.ttc`。文字幅は `ttf-parser` で測って右寄せ・中央寄せする。`PDF_FONT_REGULAR` / `PDF_FONT_BOLD` で差し替えられる
- 金額は円の `i64`、数量は `f64`（時間精算の 5.5h など）。明細の金額は四捨五入、消費税は**税率ごとに 1 回切り捨て**（インボイス制度）
- 金額の計算は `Totals::compute` に一本化する。SQL で金額を計算しない（PostgreSQL の `round(double precision)` は 0.5 を偶数側に丸め、Rust の `f64::round` と結果がずれる）
- 採番は `{EST|INV}-YYYYMMDD-{記号}{連番}`。記号は発行者設定の `number_suffix`（既定 `Y`）
- 帳票には取引先情報をスナップショットとして保存する（取引先を変更・削除しても発行済みの帳票は変わらない）
- スキーマの変更は `migrations/001_init.sql` に冪等な形（`ADD COLUMN IF NOT EXISTS` など）で追記する。起動時に毎回実行される
- 編集中の帳票は `Editor::dirty()` で未保存を判定し、タブ切り替え・別の帳票を開く・新規作成・終了の前に確認ダイアログを出す（`request_nav`）

## 帳票フォーマットで決めたこと

- 請求書の明細は「数量 = `1 ヶ月`、単価 = 500,000」のように表示する。元の PDF は単価欄に「ヶ月」が入っていたため直した
- 8% の明細があるときは、請求書の合計欄を税率別（10%対象 / 消費税10% / 8%対象 / 消費税8%）に分け、備考に「※は軽減税率対象品目」を追加する
- 明細が既定の行数（見積書 6 行、請求書 10 行）を超えたら、行の高さを縮めて 1 ページに収める（複数ページには未対応）
- 印影は発行者設定の `seal_text`（最大 3 文字を縦に並べた赤い丸印）。空欄なら印影なし

## 個人情報の扱い（重要・公開リポジトリ）

このリポジトリは公開する前提。以下を守る。

- 発行者（利用者本人）の氏名・住所・電話・口座・登録番号・メールアドレス、取引先の実データ、実際の契約金額・単価は、**コード・テスト・ドキュメント・コミットメッセージのどこにも書かない**
- 実データは `seed.local.sql`（`.gitignore` 済み）に置き、`make seed-local` で投入する。参考 PDF（`docs/reference/*.pdf`）も `*.pdf` で Git 管理外
- 利用者ごとに変わる値（超過・控除の単価など）はコードに定数で書かず、発行者設定（DB）に持たせる
- コード内のサンプル（`render_samples`）やテストには「見本 太郎」「株式会社サンプル」、月額 500,000 円・単価 3,000 円/h などの架空データだけを使う
- コミット前に `git diff --cached` に実データが含まれていないか確認する

## よく使うコマンド

```sh
make db-up            # PostgreSQL 起動
make run              # 開発実行（release）
make test             # cargo test
make samples          # target/samples にサンプル PDF（DB 不要）
make app              # target/見積書請求書.app を作成
make seed-local       # スキーマ適用 + seed.local.sql 投入
make db-shell         # psql
```

CI（`.github/workflows/ci.yml`）と同じ確認は次のとおり。push 前に通しておく。

```sh
cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
```

PDF の見た目を確認するには、`make samples` で出力した PDF を `sips -s format png <pdf> --out <png>` で画像にして見る。

## 現状と今後の候補

- 済み: 初期実装、単体テスト、サンプル PDF の目視確認、`.app` の起動と DB 接続の確認、未保存の確認ダイアログ、一覧合計の計算の一本化、CI
- 未確認: GUI での実際の操作（保存、PDF 出力、見積書→請求書、複製、取引先・設定の編集、未保存の確認ダイアログ）
- 今後の候補（未着手）:
  - 稼働時間を入力すると超過・控除の精算行を自動で計算する
  - 複数ページの明細
  - 帳票のステータス管理（送付済み・入金済み）
  - DB のバックアップ（`pg_dump`）
  - DB 接続が切れたときの再接続
  - PDF で長い明細名・備考があふれたときの折り返しや警告
  - アプリアイコン
