BIN = cargo run --release --quiet --

.PHONY: run test lint samples app clean-app seed-local db-path db-shell

run:              ## 開発実行（データは SQLite ファイル。初回起動時に自動作成）
	cargo run --release

test:
	cargo test

lint:             ## CI と同じ静的チェック
	cargo fmt --check
	cargo clippy --all-targets -- -D warnings

samples:          ## 架空データのサンプル PDF を target/samples に出力（DB 不要）
	$(BIN) --render-samples target/samples

app:              ## macOS の .app を target/見積書請求書.app に作成
	./scripts/bundle_macos.sh

clean-app:
	rm -rf "target/見積書請求書.app"

seed-local:       ## seed.local.sql（Git 管理外）をデータファイルに投入
	$(BIN) --seed seed.local.sql

db-path:          ## データファイルの場所を表示
	@$(BIN) --db-path

db-shell:         ## sqlite3 でデータファイルを開く（macOS 標準の sqlite3 を使用）
	sqlite3 "$$($(BIN) --db-path)"
