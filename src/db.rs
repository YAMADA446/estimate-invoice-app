//! データの保存（SQLite・アプリに組み込み）。
//!
//! DB は 1 ファイルで、既定は `~/Library/Application Support/見積書請求書/data.sqlite3`。
//! 環境変数 `ESTIMATE_INVOICE_DB` で別のパスを指定できる。

use std::collections::HashMap;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use chrono::NaiveDate;
use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::model::{Client, DocKind, Document, Item, Profile, Totals, build_number, fill_date_placeholders};
use crate::payroll::{Disability, MyNumbers, Payment, SingleStatus, WageRecord};

/// スキーマの変更履歴。i 番目まで適用済みなら `PRAGMA user_version` が i+1。
/// 変更するときは既存の要素を書き換えず、末尾に追加する。
const MIGRATIONS: &[&str] = &[
    include_str!("../migrations/001_init.sql"),
    include_str!("../migrations/002_subject_template_and_settings.sql"),
    include_str!("../migrations/003_wage_records.sql"),
    include_str!("../migrations/004_my_numbers.sql"),
    include_str!("../migrations/005_order_number.sql"),
];

/// 設定のキー: 前回 PDF を出力したフォルダ
pub const SETTING_PDF_DIR: &str = "pdf_dir";

pub const DB_PATH_ENV: &str = "ESTIMATE_INVOICE_DB";

/// DB ファイルのパス（環境変数 `ESTIMATE_INVOICE_DB` があればそれを使う）
pub fn default_db_path() -> PathBuf {
    if let Some(p) = std::env::var_os(DB_PATH_ENV).filter(|p| !p.is_empty()) {
        return PathBuf::from(p);
    }
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    home.join("Library/Application Support/見積書請求書/data.sqlite3")
}

pub struct Db {
    conn: Connection,
}

/// 一覧表示用
#[derive(Debug, Clone)]
pub struct DocSummary {
    pub id: i32,
    pub doc_number: String,
    pub issue_date: NaiveDate,
    pub client_name: String,
    pub title: String,
    pub total: i64,
}

impl Db {
    /// DB ファイルを開く（なければフォルダごと作る）。スキーマは未適用の分だけ適用する。
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).with_context(|| format!("フォルダを作成できません: {}", dir.display()))?;
        }
        let conn = Connection::open(path).with_context(|| format!("データファイルを開けません: {}", path.display()))?;
        // 個人番号を含むので、ほかのユーザーから読めないようにする。
        // 権限を変えられないディスク（exFAT など）でも使えるよう、失敗しても続ける
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
        Self::init(conn)
    }

    /// テスト用のメモリ上の DB
    #[cfg(test)]
    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self> {
        // 外部キー（ON DELETE CASCADE / SET NULL）は接続ごとに有効にする必要がある
        conn.pragma_update(None, "foreign_keys", true)?;
        // 削除・変更した個人番号がファイルの空き領域に残らないようにする
        conn.pragma_update(None, "secure_delete", true)?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        let mut db = Self { conn };
        db.migrate()?;
        Ok(db)
    }

    fn migrate(&mut self) -> Result<()> {
        let current: usize = self.conn.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))? as usize;
        if current > MIGRATIONS.len() {
            bail!(
                "このデータファイルは新しい版のアプリで作られています（スキーマ版 {current}）。アプリを更新してください"
            );
        }
        for (i, sql) in MIGRATIONS.iter().enumerate().skip(current) {
            let tx = self.conn.transaction()?;
            tx.execute_batch(sql).with_context(|| format!("スキーマの適用に失敗しました（版 {}）", i + 1))?;
            tx.pragma_update(None, "user_version", (i + 1) as i64)?;
            tx.commit()?;
        }
        Ok(())
    }

    #[cfg(test)]
    pub fn schema_version(&self) -> Result<i64> {
        Ok(self.conn.pragma_query_value(None, "user_version", |r| r.get(0))?)
    }

    /// SQL ファイルをまとめて実行する（`seed.local.sql` の投入用）。途中で失敗したら何も反映しない。
    pub fn execute_sql_file(&mut self, path: &Path) -> Result<()> {
        let sql = std::fs::read_to_string(path).with_context(|| format!("読み込めません: {}", path.display()))?;
        let tx = self.conn.transaction()?;
        tx.execute_batch(&sql).with_context(|| format!("SQL の実行に失敗しました: {}", path.display()))?;
        tx.commit()?;
        Ok(())
    }

    /// DB 全体を 1 ファイルに書き出す（`VACUUM INTO`）。既存のファイルは置き換える。
    pub fn backup_to(&self, dest: &Path) -> Result<()> {
        if dest.exists() {
            std::fs::remove_file(dest)
                .with_context(|| format!("既存のファイルを置き換えられません: {}", dest.display()))?;
        }
        // 個人番号を含むので、本人だけが読める空のファイルを先に作る（VACUUM INTO は空のファイルになら書き込める）
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(dest)
            .with_context(|| format!("バックアップを作成できません: {}", dest.display()))?;
        let dest_str = dest.to_str().context("保存先のパスに使えない文字が含まれています")?;
        self.conn.execute("VACUUM INTO ?1", params![dest_str]).context("バックアップに失敗しました")?;
        Ok(())
    }

    // ---------- profile ----------

    pub fn load_profile(&mut self) -> Result<Profile> {
        Ok(self.conn.query_row(
            "SELECT name, postal_code, address1, address2, registration_number, tel, bank_info,
                    seal_text, number_suffix, estimate_notes, invoice_notes, overtime_rate, invoice_subject
             FROM profile WHERE id = 1",
            [],
            |r| {
                Ok(Profile {
                    name: r.get(0)?,
                    postal_code: r.get(1)?,
                    address1: r.get(2)?,
                    address2: r.get(3)?,
                    registration_number: r.get(4)?,
                    tel: r.get(5)?,
                    bank_info: r.get(6)?,
                    seal_text: r.get(7)?,
                    number_suffix: r.get(8)?,
                    estimate_notes: r.get(9)?,
                    invoice_notes: r.get(10)?,
                    overtime_rate: r.get(11)?,
                    invoice_subject: r.get(12)?,
                })
            },
        )?)
    }

    pub fn save_profile(&mut self, p: &Profile) -> Result<()> {
        self.conn.execute(
            "UPDATE profile SET name=?1, postal_code=?2, address1=?3, address2=?4,
                    registration_number=?5, tel=?6, bank_info=?7, seal_text=?8,
                    number_suffix=?9, estimate_notes=?10, invoice_notes=?11, overtime_rate=?12,
                    invoice_subject=?13
             WHERE id = 1",
            params![
                p.name,
                p.postal_code,
                p.address1,
                p.address2,
                p.registration_number,
                p.tel,
                p.bank_info,
                p.seal_text,
                p.number_suffix,
                p.estimate_notes,
                p.invoice_notes,
                p.overtime_rate,
                p.invoice_subject,
            ],
        )?;
        Ok(())
    }

    // ---------- settings ----------

    pub fn get_setting(&self, key: &str) -> Result<Option<String>> {
        Ok(self.conn.query_row("SELECT value FROM settings WHERE key = ?1", params![key], |r| r.get(0)).optional()?)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    // ---------- clients ----------

    pub fn list_clients(&mut self) -> Result<Vec<Client>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, name, honorific, postal_code, address1, address2, default_order_number FROM clients ORDER BY name")?;
        let rows = stmt.query_map([], |r| {
            Ok(Client {
                id: Some(r.get(0)?),
                name: r.get(1)?,
                honorific: r.get(2)?,
                postal_code: r.get(3)?,
                address1: r.get(4)?,
                address2: r.get(5)?,
                default_order_number: r.get(6)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn save_client(&mut self, c: &Client) -> Result<i32> {
        match c.id {
            Some(id) => {
                self.conn.execute(
                    "UPDATE clients SET name=?2, honorific=?3, postal_code=?4, address1=?5, address2=?6,
                            default_order_number=?7
                     WHERE id=?1",
                    params![id, c.name, c.honorific, c.postal_code, c.address1, c.address2, c.default_order_number],
                )?;
                Ok(id)
            }
            None => Ok(self.conn.query_row(
                "INSERT INTO clients (name, honorific, postal_code, address1, address2, default_order_number)
                 VALUES (?1,?2,?3,?4,?5,?6) RETURNING id",
                params![c.name, c.honorific, c.postal_code, c.address1, c.address2, c.default_order_number],
                |r| r.get(0),
            )?),
        }
    }

    pub fn delete_client(&mut self, id: i32) -> Result<()> {
        self.conn.execute("DELETE FROM clients WHERE id=?1", params![id])?;
        Ok(())
    }

    // ---------- documents ----------

    pub fn list_documents(&mut self, kind: DocKind) -> Result<Vec<DocSummary>> {
        // 金額は SQL では計算せず、明細を読んで Totals::compute で出す（編集画面・PDF と同じ計算にする）
        let mut items: HashMap<i32, Vec<Item>> = HashMap::new();
        {
            let mut stmt = self.conn.prepare(
                "SELECT i.document_id, i.description, i.quantity, i.unit, i.unit_price, i.tax_rate
                 FROM document_items i JOIN documents d ON d.id = i.document_id
                 WHERE d.kind = ?1
                 ORDER BY i.document_id, i.position",
            )?;
            let mut rows = stmt.query(params![kind.as_db()])?;
            while let Some(r) = rows.next()? {
                let doc_id: i32 = r.get(0)?;
                items.entry(doc_id).or_default().push(Item {
                    description: r.get(1)?,
                    quantity: r.get(2)?,
                    unit: r.get(3)?,
                    unit_price: r.get(4)?,
                    tax_rate: r.get(5)?,
                });
            }
        }
        let mut stmt = self.conn.prepare(
            "SELECT id, doc_number, issue_date, client_name, subject
             FROM documents WHERE kind = ?1
             ORDER BY issue_date DESC, id DESC",
        )?;
        let rows = stmt.query_map(params![kind.as_db()], |r| {
            let id: i32 = r.get(0)?;
            let issue_date: NaiveDate = r.get(2)?;
            let subject: String = r.get(4)?;
            let doc_items = items.remove(&id).unwrap_or_default();
            let title = if subject.is_empty() {
                doc_items.first().map(|i| i.description.clone()).unwrap_or_default()
            } else {
                subject
            };
            let title = fill_date_placeholders(&title, issue_date);
            Ok(DocSummary {
                id,
                doc_number: r.get(1)?,
                issue_date,
                client_name: r.get(3)?,
                title,
                total: Totals::compute(&doc_items).total(),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn load_document(&mut self, id: i32) -> Result<Document> {
        let items = {
            let mut stmt = self.conn.prepare(
                "SELECT description, quantity, unit, unit_price, tax_rate
                 FROM document_items WHERE document_id=?1 ORDER BY position",
            )?;
            stmt.query_map(params![id], row_to_item)?.collect::<rusqlite::Result<Vec<_>>>()?
        };
        let doc = self
            .conn
            .query_row(
                "SELECT id, kind, doc_number, issue_date, client_id, client_name, client_honorific,
                        client_postal_code, client_address1, client_address2, subject, valid_period,
                        payment_due, notes, source_estimate_id, order_number
                 FROM documents WHERE id=?1",
                params![id],
                |r| {
                    let kind: String = r.get(1)?;
                    Ok(Document {
                        id: Some(r.get(0)?),
                        kind: DocKind::from_db(&kind),
                        doc_number: r.get(2)?,
                        issue_date: r.get(3)?,
                        client_id: r.get(4)?,
                        client_name: r.get(5)?,
                        client_honorific: r.get(6)?,
                        client_postal_code: r.get(7)?,
                        client_address1: r.get(8)?,
                        client_address2: r.get(9)?,
                        subject: r.get(10)?,
                        valid_period: r.get(11)?,
                        payment_due: r.get(12)?,
                        notes: r.get(13)?,
                        source_estimate_id: r.get(14)?,
                        order_number: r.get(15)?,
                        items: Vec::new(),
                    })
                },
            )
            .optional()?
            .with_context(|| format!("帳票が見つかりません（id={id}）"))?;
        Ok(Document { items, ..doc })
    }

    /// 次の採番（EST-YYYYMMDD-{suffix}{n}）
    pub fn next_number(&mut self, kind: DocKind, date: NaiveDate, suffix: &str) -> Result<String> {
        let mut seq = 1;
        loop {
            let n = build_number(kind, date, suffix, seq);
            let exists: bool =
                self.conn.query_row("SELECT EXISTS(SELECT 1 FROM documents WHERE doc_number=?1)", params![n], |r| {
                    r.get(0)
                })?;
            if !exists {
                return Ok(n);
            }
            seq += 1;
        }
    }

    /// 保存して ID を返す。番号が空なら採番する。
    pub fn save_document(&mut self, d: &mut Document, suffix: &str) -> Result<i32> {
        if d.doc_number.trim().is_empty() {
            d.doc_number = self.next_number(d.kind, d.issue_date, suffix)?;
        }
        let tx = self.conn.transaction()?;
        let id: i32 = match d.id {
            Some(id) => {
                tx.execute(
                    "UPDATE documents SET doc_number=?2, issue_date=?3, client_id=?4, client_name=?5,
                        client_honorific=?6, client_postal_code=?7, client_address1=?8,
                        client_address2=?9, subject=?10, valid_period=?11, payment_due=?12,
                        notes=?13, source_estimate_id=?14, order_number=?15,
                        updated_at=CURRENT_TIMESTAMP
                     WHERE id=?1",
                    params![
                        id,
                        d.doc_number,
                        d.issue_date,
                        d.client_id,
                        d.client_name,
                        d.client_honorific,
                        d.client_postal_code,
                        d.client_address1,
                        d.client_address2,
                        d.subject,
                        d.valid_period,
                        d.payment_due,
                        d.notes,
                        d.source_estimate_id,
                        d.order_number,
                    ],
                )?;
                tx.execute("DELETE FROM document_items WHERE document_id=?1", params![id])?;
                id
            }
            None => tx.query_row(
                "INSERT INTO documents (kind, doc_number, issue_date, client_id, client_name,
                    client_honorific, client_postal_code, client_address1, client_address2,
                    subject, valid_period, payment_due, notes, source_estimate_id, order_number)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15) RETURNING id",
                params![
                    d.kind.as_db(),
                    d.doc_number,
                    d.issue_date,
                    d.client_id,
                    d.client_name,
                    d.client_honorific,
                    d.client_postal_code,
                    d.client_address1,
                    d.client_address2,
                    d.subject,
                    d.valid_period,
                    d.payment_due,
                    d.notes,
                    d.source_estimate_id,
                    d.order_number,
                ],
                |r| r.get(0),
            )?,
        };
        {
            let mut stmt = tx.prepare(
                "INSERT INTO document_items (document_id, position, description, quantity, unit, unit_price, tax_rate)
                 VALUES (?1,?2,?3,?4,?5,?6,?7)",
            )?;
            for (pos, it) in d.items.iter().enumerate() {
                stmt.execute(params![
                    id,
                    pos as i64,
                    it.description,
                    it.quantity,
                    it.unit,
                    it.unit_price,
                    it.tax_rate
                ])?;
            }
        }
        tx.commit()?;
        d.id = Some(id);
        Ok(id)
    }

    pub fn delete_document(&mut self, id: i32) -> Result<()> {
        self.conn.execute("DELETE FROM documents WHERE id=?1", params![id])?;
        Ok(())
    }

    // ---------- 専従者給与 ----------

    /// 一覧（新しい年から）。件数が少ないので明細ごと読み、金額は WageRecord::compute で出す。
    pub fn list_wage_records(&mut self) -> Result<Vec<WageRecord>> {
        let ids = {
            let mut stmt = self.conn.prepare("SELECT id FROM wage_records ORDER BY year DESC, id")?;
            stmt.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<Vec<i32>>>()?
        };
        ids.into_iter().map(|id| self.load_wage_record(id)).collect()
    }

    pub fn load_wage_record(&mut self, id: i32) -> Result<WageRecord> {
        let mut rec = self
            .conn
            .query_row(
                "SELECT year, name, kana, address, birth_date, job_title, hire_date,
                        declared_social_insurance, national_pension, mutual_aid,
                        life_new, life_old, medical_care, pension_new, pension_old,
                        earthquake, old_long_term, other_income,
                        disability, single_status, working_student, remarks
                 FROM wage_records WHERE id=?1",
                params![id],
                |r| {
                    Ok(WageRecord {
                        id: Some(id),
                        year: r.get(0)?,
                        name: r.get(1)?,
                        kana: r.get(2)?,
                        address: r.get(3)?,
                        birth_date: r.get(4)?,
                        job_title: r.get(5)?,
                        hire_date: r.get(6)?,
                        declared_social_insurance: r.get(7)?,
                        national_pension: r.get(8)?,
                        mutual_aid: r.get(9)?,
                        life_new: r.get(10)?,
                        life_old: r.get(11)?,
                        medical_care: r.get(12)?,
                        pension_new: r.get(13)?,
                        pension_old: r.get(14)?,
                        earthquake: r.get(15)?,
                        old_long_term: r.get(16)?,
                        other_income: r.get(17)?,
                        disability: Disability::from_db(&r.get::<_, String>(18)?),
                        single_status: SingleStatus::from_db(&r.get::<_, String>(19)?),
                        working_student: r.get(20)?,
                        remarks: r.get(21)?,
                        ..WageRecord::default()
                    })
                },
            )
            .optional()?
            .with_context(|| format!("給与データが見つかりません（id={id}）"))?;
        let mut stmt = self.conn.prepare(
            "SELECT position, pay_date, amount, social_insurance, tax
             FROM wage_payments WHERE record_id=?1 AND kind=?2 ORDER BY position",
        )?;
        for row in stmt.query_map(params![id, "salary"], row_to_payment)? {
            let (month, p) = row?;
            let slot = usize::try_from(month - 1).ok().and_then(|i| rec.salaries.get_mut(i));
            *slot.with_context(|| format!("給料の月が正しくありません（{month}）"))? = p;
        }
        for row in stmt.query_map(params![id, "bonus"], row_to_payment)? {
            rec.bonuses.push(row?.1);
        }
        Ok(rec)
    }

    /// 支払者の個人番号（発行者設定に 1 つ）
    pub fn load_payer_number(&mut self) -> Result<Option<String>> {
        Ok(self.conn.query_row("SELECT my_number FROM profile WHERE id = 1", [], |r| r.get(0))?)
    }

    /// 支払者と、その給与データの受給者の個人番号
    pub fn load_my_numbers(&mut self, id: i32) -> Result<MyNumbers> {
        let recipient =
            self.conn.query_row("SELECT my_number FROM wage_records WHERE id=?1", params![id], |r| r.get(0))?;
        Ok(MyNumbers { payer: self.load_payer_number()?, recipient })
    }

    /// 給与データと個人番号をまとめて保存する。
    pub fn save_wage_record(&mut self, w: &mut WageRecord, numbers: &MyNumbers) -> Result<i32> {
        let tx = self.conn.transaction()?;
        let id: i32 = match w.id {
            Some(id) => id,
            None => {
                tx.query_row("INSERT INTO wage_records (year) VALUES (?1) RETURNING id", params![w.year], |r| r.get(0))?
            }
        };
        let updated = tx.execute(
            "UPDATE wage_records SET year=?2, name=?3, kana=?4, address=?5, birth_date=?6, job_title=?7,
                    hire_date=?8, declared_social_insurance=?9, national_pension=?10, mutual_aid=?11,
                    life_new=?12, life_old=?13, medical_care=?14, pension_new=?15, pension_old=?16,
                    earthquake=?17, old_long_term=?18, other_income=?19, disability=?20,
                    single_status=?21, working_student=?22, remarks=?23, my_number=?24,
                    updated_at=CURRENT_TIMESTAMP
             WHERE id=?1",
            params![
                id,
                w.year,
                w.name,
                w.kana,
                w.address,
                w.birth_date,
                w.job_title,
                w.hire_date,
                w.declared_social_insurance,
                w.national_pension,
                w.mutual_aid,
                w.life_new,
                w.life_old,
                w.medical_care,
                w.pension_new,
                w.pension_old,
                w.earthquake,
                w.old_long_term,
                w.other_income,
                w.disability.as_db(),
                w.single_status.as_db(),
                w.working_student,
                w.remarks,
                numbers.recipient,
            ],
        )?;
        if updated != 1 {
            bail!("給与データが見つかりません（id={id}）");
        }
        tx.execute("UPDATE profile SET my_number=?1 WHERE id = 1", params![numbers.payer])?;
        tx.execute("DELETE FROM wage_payments WHERE record_id=?1", params![id])?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO wage_payments (record_id, kind, position, pay_date, amount, social_insurance, tax)
                 VALUES (?1,?2,?3,?4,?5,?6,?7)",
            )?;
            for (kind, list) in [("salary", &w.salaries), ("bonus", &w.bonuses)] {
                for (i, p) in list.iter().enumerate() {
                    stmt.execute(params![id, kind, i as i64 + 1, p.pay_date, p.amount, p.social_insurance, p.tax])?;
                }
            }
        }
        tx.commit()?;
        w.id = Some(id);
        Ok(id)
    }

    pub fn delete_wage_record(&mut self, id: i32) -> Result<()> {
        self.conn.execute("DELETE FROM wage_records WHERE id=?1", params![id])?;
        Ok(())
    }
}

fn row_to_payment(r: &Row) -> rusqlite::Result<(i64, Payment)> {
    Ok((r.get(0)?, Payment { pay_date: r.get(1)?, amount: r.get(2)?, social_insurance: r.get(3)?, tax: r.get(4)? }))
}

fn row_to_item(r: &Row) -> rusqlite::Result<Item> {
    Ok(Item {
        description: r.get(0)?,
        quantity: r.get(1)?,
        unit: r.get(2)?,
        unit_price: r.get(3)?,
        tax_rate: r.get(4)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    fn sample_client(db: &mut Db) -> Client {
        let mut c = Client {
            id: None,
            name: "株式会社サンプル".into(),
            honorific: "御中".into(),
            postal_code: "123-4567".into(),
            address1: "東京都サンプル区見本町一丁目2番3号".into(),
            address2: "サンプルタワー20F".into(),
            default_order_number: "PO-SAMPLE-001".into(),
        };
        c.id = Some(db.save_client(&c).unwrap());
        c
    }

    fn sample_invoice(db: &mut Db, client: &Client) -> Document {
        let profile = db.load_profile().unwrap();
        let mut d = Document::new(DocKind::Invoice, date(2026, 10, 30), &profile);
        d.apply_client(client);
        d.subject = "2026年10月分業務委託作業請求書".into();
        d.items = vec![
            Item {
                description: "業務委託料".into(), unit: "ヶ月".into(), unit_price: 500_000, ..Item::default()
            },
            Item {
                description: "超過精算".into(), quantity: 0.5, unit: "h".into(), unit_price: 3_001, tax_rate: 10
            },
            Item {
                description: "軽減税率の品目".into(),
                quantity: 1.0,
                unit: "個".into(),
                unit_price: 105,
                tax_rate: 8,
            },
        ];
        d
    }

    #[test]
    fn new_db_has_default_profile_and_latest_schema() {
        let mut db = Db::open_in_memory().unwrap();
        assert_eq!(db.schema_version().unwrap(), MIGRATIONS.len() as i64);
        let p = db.load_profile().unwrap();
        assert_eq!(p.number_suffix, "Y");
        assert_eq!(p.overtime_rate, 3_000);
        assert!(p.invoice_notes.contains('\n'));
        assert_eq!(p.invoice_subject, "{年}年{月}月分業務委託作業請求書");
    }

    #[test]
    fn upgrades_a_version_1_file_keeping_data() {
        // 版 1 のファイル（件名テンプレート・設定テーブルの追加前）を再現する
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(MIGRATIONS[0]).unwrap();
        conn.pragma_update(None, "user_version", 1).unwrap();
        conn.execute("UPDATE profile SET name = '見本　太郎' WHERE id = 1", []).unwrap();

        let mut db = Db::init(conn).unwrap();
        assert_eq!(db.schema_version().unwrap(), MIGRATIONS.len() as i64);
        let p = db.load_profile().unwrap();
        assert_eq!(p.name, "見本　太郎");
        assert_eq!(p.invoice_subject, "{年}年{月}月分業務委託作業請求書");
        assert_eq!(db.get_setting(SETTING_PDF_DIR).unwrap(), None);
    }

    #[test]
    fn upgrades_a_version_4_file_with_empty_order_numbers() {
        // 版 4 のファイル（注文番号の追加前）に、取引先と発行済みの請求書がある状態を再現する
        let conn = Connection::open_in_memory().unwrap();
        for sql in &MIGRATIONS[..4] {
            conn.execute_batch(sql).unwrap();
        }
        conn.pragma_update(None, "user_version", 4).unwrap();
        conn.execute_batch(
            "INSERT INTO clients (id, name) VALUES (1, '株式会社サンプル');
             INSERT INTO documents (id, kind, doc_number, issue_date, client_id, client_name, subject, notes)
             VALUES (1, 'invoice', 'INV-20261030-Y1', '2026-10-30', 1, '株式会社サンプル', '件名', '備考');
             INSERT INTO document_items (document_id, position, description, unit_price)
             VALUES (1, 0, '業務委託料', 500000);",
        )
        .unwrap();

        let mut db = Db::init(conn).unwrap();
        assert_eq!(db.schema_version().unwrap(), MIGRATIONS.len() as i64);
        assert_eq!(db.list_clients().unwrap()[0].default_order_number, "");
        let mut d = db.load_document(1).unwrap();
        assert_eq!((d.order_number.as_str(), d.subject.as_str(), d.notes.as_str()), ("", "件名", "備考"));
        assert_eq!((d.doc_number.as_str(), d.totals().total()), ("INV-20261030-Y1", 550_000));
        // 開いた帳票はそのまま保存できる
        db.save_document(&mut d, "Y").unwrap();
        assert_eq!(db.load_document(1).unwrap(), d);
    }

    #[test]
    fn order_number_is_a_snapshot_of_the_client_default() {
        let mut db = Db::open_in_memory().unwrap();
        let mut client = sample_client(&mut db);
        assert_eq!(db.list_clients().unwrap(), vec![client.clone()]);
        let mut d = sample_invoice(&mut db, &client);
        let id = db.save_document(&mut d, "Y").unwrap();
        assert_eq!(db.load_document(id).unwrap().order_number, "PO-SAMPLE-001");

        // 取引先の既定値を変えても、発行済みの帳票は変わらない
        client.default_order_number = "PO-SAMPLE-002".into();
        db.save_client(&client).unwrap();
        assert_eq!(db.list_clients().unwrap(), vec![client]);
        assert_eq!(db.load_document(id).unwrap().order_number, "PO-SAMPLE-001");

        // 帳票の番号を変えて上書き保存できる
        d.order_number = "PO-SAMPLE-003".into();
        db.save_document(&mut d, "Y").unwrap();
        assert_eq!(db.load_document(id).unwrap().order_number, "PO-SAMPLE-003");
    }

    #[test]
    fn settings_are_saved_and_overwritten() {
        let db = Db::open_in_memory().unwrap();
        assert_eq!(db.get_setting(SETTING_PDF_DIR).unwrap(), None);
        db.set_setting(SETTING_PDF_DIR, "/tmp/a").unwrap();
        db.set_setting(SETTING_PDF_DIR, "/tmp/b").unwrap();
        assert_eq!(db.get_setting(SETTING_PDF_DIR).unwrap().as_deref(), Some("/tmp/b"));
    }

    #[test]
    fn reopening_a_file_keeps_data_and_does_not_reapply_schema() {
        let dir = std::env::temp_dir().join(format!("estimate-invoice-test-{}", std::process::id()));
        let path = dir.join("nested/data.sqlite3");
        let _ = std::fs::remove_dir_all(&dir);
        {
            let mut db = Db::open(&path).unwrap();
            let mut p = db.load_profile().unwrap();
            p.name = "見本　太郎".into();
            db.save_profile(&p).unwrap();
        }
        let mut db = Db::open(&path).unwrap();
        assert_eq!(db.load_profile().unwrap().name, "見本　太郎");
        assert_eq!(db.schema_version().unwrap(), MIGRATIONS.len() as i64);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn document_round_trip_and_numbering() {
        let mut db = Db::open_in_memory().unwrap();
        let client = sample_client(&mut db);
        let mut d = sample_invoice(&mut db, &client);
        let id = db.save_document(&mut d, "Y").unwrap();
        assert_eq!(d.doc_number, "INV-20261030-Y1");

        let loaded = db.load_document(id).unwrap();
        assert_eq!(loaded, d);
        assert_eq!(loaded.payment_due, Some(date(2026, 11, 30)));

        // 同じ日の 2 件目は連番が進む
        let mut d2 = sample_invoice(&mut db, &client);
        db.save_document(&mut d2, "Y").unwrap();
        assert_eq!(d2.doc_number, "INV-20261030-Y2");

        // 更新すると明細は置き換わる
        d.items.truncate(1);
        db.save_document(&mut d, "Y").unwrap();
        assert_eq!(db.load_document(id).unwrap().items.len(), 1);
    }

    #[test]
    fn duplicate_number_is_rejected() {
        let mut db = Db::open_in_memory().unwrap();
        let client = sample_client(&mut db);
        let mut a = sample_invoice(&mut db, &client);
        db.save_document(&mut a, "Y").unwrap();
        let mut b = sample_invoice(&mut db, &client);
        b.doc_number = a.doc_number.clone();
        assert!(db.save_document(&mut b, "Y").is_err());
    }

    #[test]
    fn list_totals_match_totals_compute() {
        let mut db = Db::open_in_memory().unwrap();
        let client = sample_client(&mut db);
        let mut d = sample_invoice(&mut db, &client);
        // 件名の差し込みは発行日（2026-10-30）で置き換えて表示する。保存する内容はテンプレートのまま
        d.subject = "{年}年{月}月分業務委託作業請求書".into();
        db.save_document(&mut d, "Y").unwrap();
        assert_eq!(db.load_document(d.id.unwrap()).unwrap().subject, "{年}年{月}月分業務委託作業請求書");
        let list = db.list_documents(DocKind::Invoice).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].total, d.totals().total());
        assert_eq!(list[0].title, "2026年10月分業務委託作業請求書");
        assert!(db.list_documents(DocKind::Estimate).unwrap().is_empty());
    }

    #[test]
    fn deleting_a_client_keeps_the_snapshot_on_documents() {
        let mut db = Db::open_in_memory().unwrap();
        let client = sample_client(&mut db);
        let mut d = sample_invoice(&mut db, &client);
        let id = db.save_document(&mut d, "Y").unwrap();
        db.delete_client(client.id.unwrap()).unwrap();
        let loaded = db.load_document(id).unwrap();
        assert_eq!(loaded.client_id, None);
        assert_eq!(loaded.client_name, "株式会社サンプル");
    }

    #[test]
    fn deleting_a_document_removes_its_items() {
        let mut db = Db::open_in_memory().unwrap();
        let client = sample_client(&mut db);
        let mut d = sample_invoice(&mut db, &client);
        let id = db.save_document(&mut d, "Y").unwrap();
        db.delete_document(id).unwrap();
        let left: i64 = db.conn.query_row("SELECT COUNT(*) FROM document_items", [], |r| r.get(0)).unwrap();
        assert_eq!(left, 0);
        assert!(db.load_document(id).is_err());
    }

    #[test]
    fn wage_record_round_trip() {
        let mut db = Db::open_in_memory().unwrap();
        let mut w = WageRecord {
            name: "見本　花子".into(),
            kana: "ミホン　ハナコ".into(),
            address: "東京都千代田区千代田一丁目1番1号".into(),
            birth_date: Some(date(1980, 4, 1)),
            job_title: "事務".into(),
            hire_date: Some(date(2026, 2, 1)),
            declared_social_insurance: 1,
            national_pension: 2,
            mutual_aid: 3,
            life_new: 4,
            life_old: 5,
            medical_care: 6,
            pension_new: 7,
            pension_old: 8,
            earthquake: 9,
            old_long_term: 10,
            other_income: 11,
            disability: Disability::Special,
            single_status: SingleStatus::SingleParent,
            working_student: true,
            remarks: "摘要".into(),
            ..WageRecord::default()
        };
        w.salaries[1] = Payment { pay_date: Some(date(2026, 2, 25)), amount: 80_000, social_insurance: 100, tax: 200 };
        w.bonuses.push(Payment { amount: 50_000, ..Payment::default() });
        let none = MyNumbers::default();
        let id = db.save_wage_record(&mut w, &none).unwrap();
        assert_eq!(db.load_wage_record(id).unwrap(), w);

        // 更新すると支給の行は置き換わる
        w.bonuses.clear();
        db.save_wage_record(&mut w, &none).unwrap();
        assert_eq!(db.list_wage_records().unwrap(), vec![w.clone()]);

        db.delete_wage_record(id).unwrap();
        assert!(db.load_wage_record(id).is_err());
        assert!(db.save_wage_record(&mut w, &none).is_err(), "削除済みのデータは黙って作り直さない");
        let left: i64 = db.conn.query_row("SELECT COUNT(*) FROM wage_payments", [], |r| r.get(0)).unwrap();
        assert_eq!(left, 0);
    }

    #[test]
    fn my_numbers_are_saved_and_erased() {
        let dir = std::env::temp_dir().join(format!("estimate-invoice-number-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("data.sqlite3");
        let mut db = Db::open(&path).unwrap();
        let file_has_number = || std::fs::read(&path).unwrap().windows(12).any(|w| w == b"123456789018");

        let numbers = MyNumbers { payer: None, recipient: Some("123456789018".into()) };
        let mut w = WageRecord { name: "見本　花子".into(), ..WageRecord::default() };
        let id = db.save_wage_record(&mut w, &numbers).unwrap();
        assert!(db.load_my_numbers(id).unwrap() == numbers);
        assert!(file_has_number());

        // 給与データを削除すると、受給者の番号はファイルにも残らない
        db.delete_wage_record(id).unwrap();
        assert!(!file_has_number());

        // 支払者の番号は別の給与データでも使う。発行者設定を保存しても消えない
        let numbers = MyNumbers { payer: Some("123456789018".into()), recipient: None };
        let mut w = WageRecord { name: "見本　次郎".into(), ..WageRecord::default() };
        let id = db.save_wage_record(&mut w, &numbers).unwrap();
        let p = db.load_profile().unwrap();
        db.save_profile(&p).unwrap();
        db.delete_wage_record(id).unwrap();
        assert_eq!(db.load_payer_number().unwrap(), numbers.payer);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn backup_creates_an_openable_copy() {
        let dir = std::env::temp_dir().join(format!("estimate-invoice-backup-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut db = Db::open(&dir.join("data.sqlite3")).unwrap();
        let client = sample_client(&mut db);
        let mut d = sample_invoice(&mut db, &client);
        db.save_document(&mut d, "Y").unwrap();

        let dest = dir.join("backup.sqlite3");
        db.backup_to(&dest).unwrap();
        db.backup_to(&dest).unwrap(); // 上書きもできる
        for p in [&dir.join("data.sqlite3"), &dest] {
            let mode = std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "本人だけが読める: {}", p.display());
        }
        let mut copy = Db::open(&dest).unwrap();
        assert_eq!(copy.list_documents(DocKind::Invoice).unwrap().len(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn sql_file_is_applied_atomically() {
        let dir = std::env::temp_dir().join(format!("estimate-invoice-seed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut db = Db::open_in_memory().unwrap();

        let ok = dir.join("ok.sql");
        std::fs::write(
            &ok,
            "UPDATE profile SET name = '見本　太郎'; INSERT INTO clients (name) VALUES ('株式会社サンプル');",
        )
        .unwrap();
        db.execute_sql_file(&ok).unwrap();
        assert_eq!(db.list_clients().unwrap().len(), 1);

        let bad = dir.join("bad.sql");
        std::fs::write(&bad, "INSERT INTO clients (name) VALUES ('株式会社見本'); SELECT * FROM no_such_table;")
            .unwrap();
        assert!(db.execute_sql_file(&bad).is_err());
        assert_eq!(db.list_clients().unwrap().len(), 1, "失敗した SQL の途中までの変更は残らない");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
