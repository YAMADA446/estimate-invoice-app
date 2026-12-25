-- 版 5: 注文番号（取引先の発注番号）

-- 帳票ごとの注文番号。空欄なら PDF に印字しない（版 4 以前の帳票はすべて空欄になる）
ALTER TABLE documents ADD COLUMN order_number TEXT NOT NULL DEFAULT '';

-- 取引先ごとの既定の注文番号。帳票で取引先を選んだときに写す
ALTER TABLE clients ADD COLUMN default_order_number TEXT NOT NULL DEFAULT '';
