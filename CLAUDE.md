# CLAUDE.md

見積書・請求書を作成して PDF 出力する macOS デスクトップアプリ（Rust）。利用者は個人事業主（業務委託）で、主な取引先へ毎月請求書を出す。

- リポジトリ: https://github.com/YAMADA446/estimate-invoice-app （既定ブランチ `master`）
- 使い方・セットアップは README.md を参照
- 開発マシン固有の注意（アカウント、ツールのパスなど）は `CLAUDE.local.md`（Git 管理外）に書く

## 要件（初回依頼時の決定事項）

- 言語は Rust。Mac で起動するアプリ（`make app` で `.app` バンドルを作る）
- 当初は DB を Docker の PostgreSQL で動かしていたが、アプリ単体で完結させる方針に変え、SQLite（rusqlite の `bundled`）をアプリに組み込んだ。Docker やサーバーには依存しない
- 帳票の基準フォーマットは、利用者が実際に使っていた見積書・請求書の PDF。実データを含むため `docs/reference/`（Git 管理外）に置き、レイアウトを変えるときはこれと見比べる

## 構成と技術選定

| パス | 内容 |
| --- | --- |
| `src/model.rs` | ドメインモデル、税計算（`Totals`）、採番、書式。単体テストもここ |
| `src/db.rs` | rusqlite による SQLite アクセス。起動時に未適用のスキーマ（`MIGRATIONS`）を適用、バックアップ（`VACUUM INTO`）。DB のテストもここ（メモリ上の DB を使う） |
| `src/pdf.rs` | krilla による PDF 描画。座標は pt・左上原点、A4（595.28×841.89） |
| `src/payroll.rs` | 専従者給与のモデル、年末調整の計算（`WageRecord::compute`）、個人番号の検査。令和8年（2026年）分のみ |
| `src/payroll_pdf.rs` | 給与支払報告書・源泉徴収票（A4 横に左右 2 枚）と源泉徴収簿の PDF |
| `src/app.rs` | egui の GUI（タブ: 見積書 / 請求書 / 専従者給与 / 取引先 / 発行者設定） |
| `src/app/wage.rs` | 「専従者給与」タブ。画面なしで描画・保存するテストもここ |
| `src/main.rs` | フォント設定、起動。`--render-samples DIR` で DB なしのサンプル PDF 出力 |

- GUI は egui/eframe **0.38**。この版では `eframe::App` の必須メソッドが `fn ui(&mut self, ui: &mut egui::Ui, frame)`、パネルは `egui::Panel::left/top(..)`、`.default_size()`、`CentralPanel::default().show(ui, ..)` の形。古い記事の `update(ctx, ..)` / `SidePanel` は使えない。API が不明なときは `~/.cargo/registry/src/*/egui-0.38.0` のソースを確認する
- `egui::Grid` の最終列以外に置く `TextEdit` は、`desired_width` だけでは 40pt に縮む。幅を決めた 1 行の入力欄は `text_field(text, 幅)`（`src/app.rs`）を使う
- PDF は krilla 0.8（TTC や CFF のフォントを扱え、サブセット埋め込みできる）。フォントは `/System/Library/Fonts/ヒラギノ角ゴシック W3/W6.ttc`。文字幅は `ttf-parser` で測って右寄せ・中央寄せする。`PDF_FONT_REGULAR` / `PDF_FONT_BOLD` で差し替えられる
- 金額は円の `i64`、数量は `f64`（時間精算の 5.5h など）。明細の金額は四捨五入、消費税は**税率ごとに 1 回切り捨て**（インボイス制度）
- 金額の計算は `Totals::compute` に一本化する。SQL で金額を計算しない（DB の丸め関数は Rust の `f64::round` と結果がずれることがある。PostgreSQL 時代に 0.5 の偶数丸めで実際にずれた）
- データは SQLite の 1 ファイル。既定は `~/Library/Application Support/見積書請求書/data.sqlite3`、環境変数 `ESTIMATE_INVOICE_DB` で変更できる。日付は `YYYY-MM-DD` の文字列で保存する（rusqlite の `chrono` 機能）
- 帳票の内容に関わらない設定（前回の PDF 出力先など）は `settings` テーブル（キーと値）に置く
- 接続ごとに `PRAGMA foreign_keys = ON` が必要（`ON DELETE CASCADE / SET NULL` を効かせるため）。`Db::init` で設定している
- 採番は `{EST|INV}-YYYYMMDD-{記号}{連番}`。記号は発行者設定の `number_suffix`（既定 `Y`）
- 帳票には取引先情報をスナップショットとして保存する（取引先を変更・削除しても発行済みの帳票は変わらない）
- スキーマの変更は `migrations/002_xxx.sql` のように新しいファイルを作り、`src/db.rs` の `MIGRATIONS` の末尾に追加する。適用済みの版は `PRAGMA user_version` で管理し、既存のファイルは書き換えない（SQLite には `ADD COLUMN IF NOT EXISTS` がない）
- 編集中の帳票は `Editor::dirty()` で未保存を判定し、タブ切り替え・別の帳票を開く・新規作成・終了の前に確認ダイアログを出す（`request_nav`）

## 帳票フォーマットで決めたこと

- 請求書の明細は「数量 = `1 ヶ月`、単価 = 500,000」のように表示する。元の PDF は単価欄に「ヶ月」が入っていたため直した
- 8% の明細があるときは、請求書の合計欄を税率別（10%対象 / 消費税10% / 8%対象 / 消費税8%）に分け、備考に「※は軽減税率対象品目」を追加する
- 明細が既定の行数（見積書 6 行、請求書 10 行）を超えたら、行の高さを縮めて 1 ページに収める（複数ページには未対応）
- 件名・品名の `{年}` `{月}` `{日}` `{前月の年}` `{前月}` `{翌月の年}` `{翌月}` は、保存時はそのまま残し、表示（PDF・一覧）のときに発行日で置き換える（`model::fill_date_placeholders`）。新規の請求書の件名は発行者設定の `invoice_subject`
- 注文番号（`documents.order_number`）は、請求書では件名の下、見積書では宛先の下に「注文番号: XXX」と印字する。空欄なら何も印字しない。取引先の `default_order_number` は帳票で取引先を選んだときに写し（`Document::apply_client`）、入力済みの番号は別の取引先に変えたときだけ置き換える。複製・請求書の作成では元の番号を引き継ぎ、元が空のときだけ既定値で補う（`Document::fill_blank_order_number`）
- 印影は発行者設定の `seal_text`（最大 3 文字を縦に並べた赤い丸印）。空欄なら印影なし

## 専従者給与・源泉徴収票で決めたこと

- 税額・控除額は毎年変わる。値は記憶や前年の表で書かず、国税庁のその年分の資料（「年末調整のしかた」「法定調書の作成と提出の手引」）で確認する。令和8年分は基礎控除 104 万円（合計所得 489 万円以下）、給与所得控除の最低 74 万円
- テストの期待値には、国税庁の手引にある計算例・記入例を使う
- 年を増やすときは `YEAR` と計算表を年で分ける（令和9年分からは源泉徴収税額表も変わる）。対応していない年は `compute` がエラーを返す
- 令和8年分から、市区町村に給与支払報告書を出せば税務署用の源泉徴収票は不要（みなし提出の特例）。そのため税務署提出用は出力しない。税務署に書面で出す様式は機械読み取り用なので、自前で描画したものは使えない
- 国税庁の様式 PDF は「ページの組み込み」が許可されていないので、埋め込まずに自前で描画する。座標は公開様式の実測値。左右の票は同じ座標を使い、横に 410pt ずらす
- 左上の丸数字は住民税の年度（令和8年分の給与なら 9）
- 個人番号（マイナンバー）は DB に平文で保存する（当初は保存しない設計だったが、利用者の依頼で 2026-12-14 に変更）。受給者は `wage_records.my_number`、支払者は `profile.my_number`。`WageRecord` / `Profile` には入れず、`MyNumbers` として別に読み書きする（一覧やデバッグ表示に混ぜない）。ログやエラーメッセージにも番号を出さない
- 個人番号を含むため、データファイルとバックアップは権限 600 にし、`PRAGMA secure_delete` で削除した値をファイルに残さない
- テストとサンプルの個人番号は架空の `123456789018` を使う
- 受給者の氏名・住所は年ごとのデータ（`wage_records`）に持ち、年をまたいで共有しない
- 対象外: 受給者本人の配偶者控除・扶養控除・特定親族特別控除、住宅借入金等特別控除、前職の通算、中途退職、乙欄、毎月の源泉徴収税額の自動計算

## 個人情報の扱い（重要・公開リポジトリ）

このリポジトリは公開する前提。以下を守る。

- 発行者（利用者本人）と専従者の氏名・住所・電話・口座・登録番号・メールアドレス・個人番号（マイナンバー）・生年月日、取引先の実データ、実際の契約金額・単価は、**コード・テスト・ドキュメント・コミットメッセージのどこにも書かない**
- 実データは `seed.local.sql`（`.gitignore` 済み・SQLite の SQL）に置き、`make seed-local` で投入する。何度実行しても重複しない書き方（`INSERT OR IGNORE`、`WHERE NOT EXISTS`）にする。参考 PDF（`docs/reference/*.pdf`）も `*.pdf` で Git 管理外
- 利用者ごとに変わる値（超過・控除の単価など）はコードに定数で書かず、発行者設定（DB）に持たせる
- コード内のサンプル（`render_samples`）やテストには「見本 太郎」「株式会社サンプル」、月額 500,000 円・単価 3,000 円/h などの架空データだけを使う
- コミット前に `git diff --cached` に実データが含まれていないか確認する

## よく使うコマンド

```sh
make run              # 開発実行（release）。データファイルは初回起動時に自動作成
make test             # cargo test
make lint             # fmt --check と clippy（CI と同じ）
make samples          # target/samples にサンプル PDF（DB 不要）
make app              # target/見積書請求書.app を作成
make seed-local       # seed.local.sql を投入（--seed）
make db-path          # データファイルの場所を表示（--db-path）
make db-shell         # sqlite3 でデータファイルを開く
```

CI（`.github/workflows/ci.yml`）と同じ確認は次のとおり。push 前に通しておく。

```sh
cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
```

PDF の見た目を確認するには、`make samples` で出力した PDF を `sips -s format png <pdf> --out <png>` で画像にして見る。

## 現状と今後の候補

- 済み: 初期実装、単体テスト、サンプル PDF の目視確認、`.app` の起動と DB 接続の確認、未保存の確認ダイアログ、一覧合計の計算の一本化、CI、PostgreSQL（Docker）から SQLite への移行、バックアップ機能
- 未確認: GUI での実際の操作（保存、PDF 出力、見積書→請求書、複製、取引先・設定の編集、未保存の確認ダイアログ、バックアップの保存、専従者給与タブ）
- 今後の候補（未着手）:
  - 専従者給与: 令和9年分、扶養親族がいる受給者、毎月の源泉徴収税額の計算
  - 稼働時間を入力すると超過・控除の精算行を自動で計算する
  - 複数ページの明細
  - 帳票のステータス管理（送付済み・入金済み）
  - PDF で長い明細名・備考があふれたときの折り返しや警告
  - アプリアイコン
