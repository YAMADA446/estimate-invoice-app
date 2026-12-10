-- 版 2: 請求書の件名のテンプレートと、アプリの設定（前回の出力先など）

-- 新規の請求書の件名。{年} {月} などは発行日で置き換えて表示する（src/model.rs の fill_date_placeholders）
ALTER TABLE profile ADD COLUMN invoice_subject TEXT NOT NULL DEFAULT '{年}年{月}月分業務委託作業請求書';

-- 画面の状態など、帳票の内容に関わらない設定（キーと値）
CREATE TABLE settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
