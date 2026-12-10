PSQL = docker compose exec -T db psql -v ON_ERROR_STOP=1 -U app -d estimate_invoice

.PHONY: db-up db-down db-shell migrate seed-local run test samples app clean-app

db-up:            ## PostgreSQL を起動
	docker compose up -d --wait

db-down:          ## PostgreSQL を停止（データは volume に残る）
	docker compose down

db-shell:         ## psql に接続
	docker compose exec db psql -U app -d estimate_invoice

migrate: db-up    ## スキーマ適用（アプリ起動時にも自動適用される）
	$(PSQL) < migrations/001_init.sql

seed-local: migrate  ## seed.local.sql（Git 管理外）を投入
	$(PSQL) < seed.local.sql

run: db-up        ## 開発実行
	cargo run --release

test:
	cargo test

samples:          ## ダミーデータのサンプル PDF を target/samples に出力（DB 不要）
	cargo run --release -- --render-samples target/samples

app:              ## macOS の .app を target/見積書請求書.app に作成
	./scripts/bundle_macos.sh

clean-app:
	rm -rf "target/見積書請求書.app"
