-- 起動時にアプリが毎回実行する（冪等）
CREATE TABLE IF NOT EXISTS profile (
    id                  INT PRIMARY KEY DEFAULT 1 CHECK (id = 1),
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
    invoice_notes       TEXT NOT NULL DEFAULT ''
);
INSERT INTO profile (id, estimate_notes, invoice_notes) VALUES (
    1,
    E'「※」は軽減税率対象品目です\n・業務内容：\n・委託期間：\n・精算条件：140h 〜 180h/月（超過・控除単価：￥3,000/h）\n・支払条件：月末締め翌月末日払い（振込手数料は貴社負担）\n・貴社承認の上での宿泊及び出張が発生した場合は、別途実費を御請求させて頂きます。',
    E'お支払い期日が金融機関休業日の場合は、その翌営業日をお振込み期日とさせて頂きます。\n本書受領後7日以内に諾否のご連絡をお願いします。\n尚、連絡がない場合は承諾いただいたものと致します'
) ON CONFLICT (id) DO NOTHING;

-- 追加カラム（既存の DB にも適用される）
ALTER TABLE profile ADD COLUMN IF NOT EXISTS overtime_rate BIGINT NOT NULL DEFAULT 3000;

CREATE TABLE IF NOT EXISTS clients (
    id          SERIAL PRIMARY KEY,
    name        TEXT NOT NULL,
    honorific   TEXT NOT NULL DEFAULT '御中',
    postal_code TEXT NOT NULL DEFAULT '',
    address1    TEXT NOT NULL DEFAULT '',
    address2    TEXT NOT NULL DEFAULT '',
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS documents (
    id                 SERIAL PRIMARY KEY,
    kind               TEXT NOT NULL CHECK (kind IN ('estimate', 'invoice')),
    doc_number         TEXT NOT NULL UNIQUE,
    issue_date         DATE NOT NULL,
    client_id          INT REFERENCES clients(id) ON DELETE SET NULL,
    client_name        TEXT NOT NULL DEFAULT '',
    client_honorific   TEXT NOT NULL DEFAULT '御中',
    client_postal_code TEXT NOT NULL DEFAULT '',
    client_address1    TEXT NOT NULL DEFAULT '',
    client_address2    TEXT NOT NULL DEFAULT '',
    subject            TEXT NOT NULL DEFAULT '',
    valid_period       TEXT NOT NULL DEFAULT '',
    payment_due        DATE,
    notes              TEXT NOT NULL DEFAULT '',
    source_estimate_id INT REFERENCES documents(id) ON DELETE SET NULL,
    created_at         TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at         TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS documents_kind_date_idx ON documents (kind, issue_date DESC);

CREATE TABLE IF NOT EXISTS document_items (
    id          SERIAL PRIMARY KEY,
    document_id INT NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    position    INT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    quantity    DOUBLE PRECISION NOT NULL DEFAULT 1,
    unit        TEXT NOT NULL DEFAULT '',
    unit_price  BIGINT NOT NULL DEFAULT 0,
    tax_rate    INT NOT NULL DEFAULT 10 CHECK (tax_rate IN (8, 10))
);
CREATE INDEX IF NOT EXISTS document_items_doc_idx ON document_items (document_id, position);
