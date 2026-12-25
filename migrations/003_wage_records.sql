-- 版 3: 専従者給与（源泉徴収票・源泉徴収簿）

-- 受給者 1 人・1 年分。氏名・住所はその年の書類の内容として、年ごとに持つ。
-- 個人番号（マイナンバー）は保存しない（PDF を作るときだけ入力する）。
CREATE TABLE wage_records (
    id                        INTEGER PRIMARY KEY,
    year                      INTEGER NOT NULL,
    name                      TEXT NOT NULL DEFAULT '',
    kana                      TEXT NOT NULL DEFAULT '',
    address                   TEXT NOT NULL DEFAULT '',
    birth_date                TEXT,
    job_title                 TEXT NOT NULL DEFAULT '',
    hire_date                 TEXT,
    declared_social_insurance INTEGER NOT NULL DEFAULT 0,
    national_pension          INTEGER NOT NULL DEFAULT 0,
    mutual_aid                INTEGER NOT NULL DEFAULT 0,
    life_new                  INTEGER NOT NULL DEFAULT 0,
    life_old                  INTEGER NOT NULL DEFAULT 0,
    medical_care              INTEGER NOT NULL DEFAULT 0,
    pension_new               INTEGER NOT NULL DEFAULT 0,
    pension_old               INTEGER NOT NULL DEFAULT 0,
    earthquake                INTEGER NOT NULL DEFAULT 0,
    old_long_term             INTEGER NOT NULL DEFAULT 0,
    other_income              INTEGER NOT NULL DEFAULT 0,
    disability                TEXT NOT NULL DEFAULT 'none' CHECK (disability IN ('none', 'general', 'special')),
    single_status             TEXT NOT NULL DEFAULT 'none' CHECK (single_status IN ('none', 'widow', 'single_parent')),
    working_student           INTEGER NOT NULL DEFAULT 0,
    remarks                   TEXT NOT NULL DEFAULT '',
    created_at                TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at                TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

-- 給料は position = 1〜12（月）、賞与は 1〜
CREATE TABLE wage_payments (
    id               INTEGER PRIMARY KEY,
    record_id        INTEGER NOT NULL REFERENCES wage_records(id) ON DELETE CASCADE,
    kind             TEXT NOT NULL CHECK (kind IN ('salary', 'bonus')),
    position         INTEGER NOT NULL,
    pay_date         TEXT,
    amount           INTEGER NOT NULL DEFAULT 0,
    social_insurance INTEGER NOT NULL DEFAULT 0,
    tax              INTEGER NOT NULL DEFAULT 0,
    UNIQUE (record_id, kind, position)
);
