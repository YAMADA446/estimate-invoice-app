-- 初期スキーマ（SQLite）
-- 適用済みかどうかは PRAGMA user_version で管理する（src/db.rs の MIGRATIONS）。
-- 日付は ISO 8601 の文字列（YYYY-MM-DD）、金額は円の整数で保存する。

CREATE TABLE profile (
    id                  INTEGER PRIMARY KEY CHECK (id = 1),
    name                TEXT NOT NULL DEFAULT '',
    postal_code         TEXT NOT NULL DEFAULT '',
    address1            TEXT NOT NULL DEFAULT '',
    address2            TEXT NOT NULL DEFAULT '',
    registration_number TEXT NOT NULL DEFAULT '',
    tel                 TEXT NOT NULL DEFAULT '',
    bank_info           TEXT NOT NULL DEFAULT '',
    seal_text           TEXT NOT NULL DEFAULT '',
    number_suffix       TEXT NOT NULL DEFAULT 'Y',
    estimate_notes      TEXT NOT NULL DEFAULT '',
    invoice_notes       TEXT NOT NULL DEFAULT '',
    overtime_rate       INTEGER NOT NULL DEFAULT 3000
);

INSERT INTO profile (id, estimate_notes, invoice_notes) VALUES (
    1,
    '「※」は軽減税率対象品目です
・業務内容：
・委託期間：
・精算条件：140h 〜 180h/月（超過・控除単価：￥3,000/h）
・支払条件：月末締め翌月末日払い（振込手数料は貴社負担）
・貴社承認の上での宿泊及び出張が発生した場合は、別途実費を御請求させて頂きます。',
    'お支払い期日が金融機関休業日の場合は、その翌営業日をお振込み期日とさせて頂きます。
本書受領後7日以内に諾否のご連絡をお願いします。
尚、連絡がない場合は承諾いただいたものと致します'
);

CREATE TABLE clients (
    id          INTEGER PRIMARY KEY,
    name        TEXT NOT NULL,
    honorific   TEXT NOT NULL DEFAULT '御中',
    postal_code TEXT NOT NULL DEFAULT '',
    address1    TEXT NOT NULL DEFAULT '',
    address2    TEXT NOT NULL DEFAULT '',
    created_at  TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE documents (
    id                 INTEGER PRIMARY KEY,
    kind               TEXT NOT NULL CHECK (kind IN ('estimate', 'invoice')),
    doc_number         TEXT NOT NULL UNIQUE,
    issue_date         TEXT NOT NULL,
    client_id          INTEGER REFERENCES clients(id) ON DELETE SET NULL,
    client_name        TEXT NOT NULL DEFAULT '',
    client_honorific   TEXT NOT NULL DEFAULT '御中',
    client_postal_code TEXT NOT NULL DEFAULT '',
    client_address1    TEXT NOT NULL DEFAULT '',
    client_address2    TEXT NOT NULL DEFAULT '',
    subject            TEXT NOT NULL DEFAULT '',
    valid_period       TEXT NOT NULL DEFAULT '',
    payment_due        TEXT,
    notes              TEXT NOT NULL DEFAULT '',
    source_estimate_id INTEGER REFERENCES documents(id) ON DELETE SET NULL,
    created_at         TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at         TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX documents_kind_date_idx ON documents (kind, issue_date DESC);

CREATE TABLE document_items (
    id          INTEGER PRIMARY KEY,
    document_id INTEGER NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    position    INTEGER NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    quantity    REAL NOT NULL DEFAULT 1,
    unit        TEXT NOT NULL DEFAULT '',
    unit_price  INTEGER NOT NULL DEFAULT 0,
    tax_rate    INTEGER NOT NULL DEFAULT 10 CHECK (tax_rate IN (8, 10))
);
CREATE INDEX document_items_doc_idx ON document_items (document_id, position);
