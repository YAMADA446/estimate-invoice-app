# 見積書・請求書作成アプリ（Rust / macOS）

[![CI](https://github.com/YAMADA446/estimate-invoice-app/actions/workflows/ci.yml/badge.svg)](https://github.com/YAMADA446/estimate-invoice-app/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

個人事業主が毎月の見積書・請求書を作成・管理し、PDF で出力するための macOS デスクトップアプリです。
自分の業務で実際に使っていた帳票を、入力・計算・採番・出力まで一貫して扱えるように作り直しました。

- GUI: [egui / eframe](https://github.com/emilk/egui) 0.38（ネイティブウィンドウ）
- PDF: [krilla](https://github.com/LaurenzV/krilla) 0.8（macOS 標準のヒラギノ角ゴをサブセット埋め込み）
- DB: PostgreSQL 16（Docker Compose）

## 機能

- 見積書・請求書の作成、編集、複製、削除（一覧は発行日の新しい順）
- 見積書から請求書を作成（宛先・明細を引き継ぐ）
- 番号の自動採番：`EST-YYYYMMDD-Y1` / `INV-YYYYMMDD-Y1`（`Y` は発行者設定で変更可）
- 明細：数量（小数可）、単位、単価、税率 10% / 8%（軽減税率は「※」を表示）
- 税計算：税率ごとに 1 回だけ端数を切り捨てる（インボイス制度対応）
- 時間精算の行（例: 超過 5.5h × ¥3,000）をボタン 1 つで追加（単価は発行者設定で変更可）
- 取引先マスタ、発行者設定（住所・登録番号・振込先・印影・備考の初期値）
- 請求書の支払期限は既定で「翌月末日」
- 未保存の変更があるときは、画面の切り替えや終了の前に確認する

## 設計のポイント

- **金額は整数（円）で扱い、計算は 1 か所に集約**：明細の金額は四捨五入、消費税は税率ごとに 1 回だけ切り捨て（`Totals::compute`）。一覧・編集画面・PDF がすべて同じ計算を通るので、表示によって金額がずれない
- **発行済みの帳票は変わらない**：宛先は取引先マスタへの参照に加えてスナップショットとして保存し、取引先を変更・削除しても過去の帳票はそのまま残す
- **DB なしで PDF を確認できる**：`--render-samples` で架空データのサンプル PDF を出力でき、CI でも生成してアーティファクトとして保存している
- **個人情報をリポジトリに入れない**：氏名・住所・口座・取引先・契約単価などの実データは Git 管理外の `seed.local.sql` と DB にだけ置く。コードとテストは架空データのみ

## セットアップ

前提: Rust（rustup）、Docker（Docker Desktop / Rancher Desktop など）、macOS（PDF 出力にヒラギノを使用）

```sh
make db-up      # PostgreSQL を起動（127.0.0.1:55432）
make run        # アプリを起動（起動時にスキーマを自動適用）
```

macOS アプリ（.app）として使う場合:

```sh
make app        # target/見積書請求書.app を作成
open "target/見積書請求書.app"
```

`/Applications` にコピーして使えます。DB（Docker）は事前に起動しておいてください。

### 接続先の変更

環境変数 `DATABASE_URL` で接続先を指定できます。既定値は
`host=127.0.0.1 port=55432 user=app password=app dbname=estimate_invoice` です。

既定のユーザー名・パスワードはローカル開発用です。DB のポートは `127.0.0.1` にだけ公開しているため、ほかのマシンからは接続できません。変えたいときは、`.env`（Git 管理外）に `POSTGRES_PASSWORD` を書いて `docker compose` に渡し、アプリには同じ値を `DATABASE_URL` で渡します。

### 初期データ

個人情報を含む初期データは `seed.local.sql`（Git 管理外）に置き、`make seed-local` で投入します。

## 使い方

1. 「発行者設定」で氏名・住所・登録番号・振込先・印影の文字・超過/控除の単価を登録
2. 「取引先」で宛先を登録
3. 「見積書」タブで「＋ 新規作成」→ 取引先を選び、明細を入力 →「保存」→「PDF 出力」
4. 見積書の「➡ 請求書を作成」で請求書へ。毎月の請求は前月の請求書を「複製」して月を書き換える

## 開発

```sh
make test       # 単体テスト（税計算・採番など）
make samples    # 架空データのサンプル PDF を target/samples に出力（DB 不要）
make db-shell   # psql
cargo fmt --check && cargo clippy --all-targets -- -D warnings   # CI と同じ静的チェック
```

| パス | 内容 |
| --- | --- |
| `src/model.rs` | ドメインモデル、税計算、採番、書式（単体テスト） |
| `src/db.rs` | PostgreSQL アクセス（同期クライアント、プレースホルダーでパラメーターを渡す） |
| `src/pdf.rs` | 見積書・請求書の PDF レイアウト |
| `src/app.rs` | GUI |
| `migrations/001_init.sql` | スキーマ（冪等、起動時に適用） |
| `.github/workflows/ci.yml` | fmt / clippy / test / サンプル PDF の生成 / `cargo audit` |

## ライセンス

[MIT](LICENSE)
