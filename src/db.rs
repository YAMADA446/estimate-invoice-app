//! PostgreSQL（Docker）へのアクセス。

use std::collections::HashMap;

use anyhow::{Context, Result};
use chrono::NaiveDate;
use postgres::{Client as PgClient, NoTls, Row};

use crate::model::{Client, DocKind, Document, Item, Profile, Totals, build_number};

const SCHEMA: &str = include_str!("../migrations/001_init.sql");

pub const DEFAULT_DATABASE_URL: &str = "host=127.0.0.1 port=55432 user=app password=app dbname=estimate_invoice";

pub fn database_url() -> String {
    std::env::var("DATABASE_URL").unwrap_or_else(|_| DEFAULT_DATABASE_URL.to_string())
}

/// 画面表示用に接続文字列のパスワードを伏せる（`password=...` 形式と `postgres://user:pass@host` 形式）
pub fn redact_password(url: &str) -> String {
    if let Some((scheme, rest)) = url.split_once("://") {
        if let Some((userinfo, host)) = rest.split_once('@')
            && let Some((user, _)) = userinfo.split_once(':')
        {
            return format!("{scheme}://{user}:***@{host}");
        }
        return url.to_string();
    }
    url.split_whitespace()
        .map(|kv| if kv.starts_with("password=") { "password=***" } else { kv })
        .collect::<Vec<_>>()
        .join(" ")
}

pub struct Db {
    conn: PgClient,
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
    pub fn connect(url: &str) -> Result<Self> {
        let mut conn = PgClient::connect(url, NoTls)
            .with_context(|| "データベースに接続できません。`docker compose up -d` を実行してください")?;
        conn.batch_execute(SCHEMA).context("スキーマの適用に失敗しました")?;
        Ok(Self { conn })
    }

    // ---------- profile ----------

    pub fn load_profile(&mut self) -> Result<Profile> {
        let r = self.conn.query_one(
            "SELECT name, postal_code, address1, address2, registration_number, tel, bank_info,
                    seal_text, number_suffix, estimate_notes, invoice_notes, overtime_rate
             FROM profile WHERE id = 1",
            &[],
        )?;
        Ok(Profile {
            name: r.get(0),
            postal_code: r.get(1),
            address1: r.get(2),
            address2: r.get(3),
            registration_number: r.get(4),
            tel: r.get(5),
            bank_info: r.get(6),
            seal_text: r.get(7),
            number_suffix: r.get(8),
            estimate_notes: r.get(9),
            invoice_notes: r.get(10),
            overtime_rate: r.get(11),
        })
    }

    pub fn save_profile(&mut self, p: &Profile) -> Result<()> {
        self.conn.execute(
            "UPDATE profile SET name=$1, postal_code=$2, address1=$3, address2=$4,
                    registration_number=$5, tel=$6, bank_info=$7, seal_text=$8,
                    number_suffix=$9, estimate_notes=$10, invoice_notes=$11, overtime_rate=$12
             WHERE id = 1",
            &[
                &p.name,
                &p.postal_code,
                &p.address1,
                &p.address2,
                &p.registration_number,
                &p.tel,
                &p.bank_info,
                &p.seal_text,
                &p.number_suffix,
                &p.estimate_notes,
                &p.invoice_notes,
                &p.overtime_rate,
            ],
        )?;
        Ok(())
    }

    // ---------- clients ----------

    pub fn list_clients(&mut self) -> Result<Vec<Client>> {
        let rows = self
            .conn
            .query("SELECT id, name, honorific, postal_code, address1, address2 FROM clients ORDER BY name", &[])?;
        Ok(rows
            .iter()
            .map(|r| Client {
                id: Some(r.get(0)),
                name: r.get(1),
                honorific: r.get(2),
                postal_code: r.get(3),
                address1: r.get(4),
                address2: r.get(5),
            })
            .collect())
    }

    pub fn save_client(&mut self, c: &Client) -> Result<i32> {
        match c.id {
            Some(id) => {
                self.conn.execute(
                    "UPDATE clients SET name=$2, honorific=$3, postal_code=$4, address1=$5, address2=$6
                     WHERE id=$1",
                    &[&id, &c.name, &c.honorific, &c.postal_code, &c.address1, &c.address2],
                )?;
                Ok(id)
            }
            None => {
                let r = self.conn.query_one(
                    "INSERT INTO clients (name, honorific, postal_code, address1, address2)
                     VALUES ($1,$2,$3,$4,$5) RETURNING id",
                    &[&c.name, &c.honorific, &c.postal_code, &c.address1, &c.address2],
                )?;
                Ok(r.get(0))
            }
        }
    }

    pub fn delete_client(&mut self, id: i32) -> Result<()> {
        self.conn.execute("DELETE FROM clients WHERE id=$1", &[&id])?;
        Ok(())
    }

    // ---------- documents ----------

    pub fn list_documents(&mut self, kind: DocKind) -> Result<Vec<DocSummary>> {
        // 金額は SQL では計算せず、明細を読んで Totals::compute で出す。
        // （PostgreSQL の round(double precision) は 0.5 を偶数側に丸めるため、編集画面・PDF とずれる）
        let docs = self.conn.query(
            "SELECT id, doc_number, issue_date, client_name, subject
             FROM documents WHERE kind = $1
             ORDER BY issue_date DESC, id DESC",
            &[&kind.as_db()],
        )?;
        let mut items: HashMap<i32, Vec<Item>> = HashMap::new();
        for r in self.conn.query(
            "SELECT i.document_id, i.description, i.quantity, i.unit, i.unit_price, i.tax_rate
             FROM document_items i JOIN documents d ON d.id = i.document_id
             WHERE d.kind = $1
             ORDER BY i.document_id, i.position",
            &[&kind.as_db()],
        )? {
            let doc_id: i32 = r.get(0);
            items.entry(doc_id).or_default().push(Item {
                description: r.get(1),
                quantity: r.get(2),
                unit: r.get(3),
                unit_price: r.get(4),
                tax_rate: r.get(5),
            });
        }
        Ok(docs
            .iter()
            .map(|r| {
                let id: i32 = r.get(0);
                let subject: String = r.get(4);
                let doc_items = items.remove(&id).unwrap_or_default();
                let title = if subject.is_empty() {
                    doc_items.first().map(|i| i.description.clone()).unwrap_or_default()
                } else {
                    subject
                };
                DocSummary {
                    id,
                    doc_number: r.get(1),
                    issue_date: r.get(2),
                    client_name: r.get(3),
                    title,
                    total: Totals::compute(&doc_items).total(),
                }
            })
            .collect())
    }

    pub fn load_document(&mut self, id: i32) -> Result<Document> {
        let r = self.conn.query_one(
            "SELECT id, kind, doc_number, issue_date, client_id, client_name, client_honorific,
                    client_postal_code, client_address1, client_address2, subject, valid_period,
                    payment_due, notes, source_estimate_id
             FROM documents WHERE id=$1",
            &[&id],
        )?;
        let items = self
            .conn
            .query(
                "SELECT description, quantity, unit, unit_price, tax_rate
                 FROM document_items WHERE document_id=$1 ORDER BY position",
                &[&id],
            )?
            .iter()
            .map(row_to_item)
            .collect();
        let kind: String = r.get(1);
        Ok(Document {
            id: Some(r.get(0)),
            kind: DocKind::from_db(&kind),
            doc_number: r.get(2),
            issue_date: r.get(3),
            client_id: r.get(4),
            client_name: r.get(5),
            client_honorific: r.get(6),
            client_postal_code: r.get(7),
            client_address1: r.get(8),
            client_address2: r.get(9),
            subject: r.get(10),
            valid_period: r.get(11),
            payment_due: r.get(12),
            notes: r.get(13),
            source_estimate_id: r.get(14),
            items,
        })
    }

    /// 次の採番（EST-YYYYMMDD-{suffix}{n}）
    pub fn next_number(&mut self, kind: DocKind, date: NaiveDate, suffix: &str) -> Result<String> {
        let mut seq = 1;
        loop {
            let n = build_number(kind, date, suffix, seq);
            let exists: bool =
                self.conn.query_one("SELECT EXISTS(SELECT 1 FROM documents WHERE doc_number=$1)", &[&n])?.get(0);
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
        let mut tx = self.conn.transaction()?;
        let id: i32 = match d.id {
            Some(id) => {
                tx.execute(
                    "UPDATE documents SET doc_number=$2, issue_date=$3, client_id=$4, client_name=$5,
                        client_honorific=$6, client_postal_code=$7, client_address1=$8,
                        client_address2=$9, subject=$10, valid_period=$11, payment_due=$12,
                        notes=$13, source_estimate_id=$14, updated_at=now()
                     WHERE id=$1",
                    &[
                        &id,
                        &d.doc_number,
                        &d.issue_date,
                        &d.client_id,
                        &d.client_name,
                        &d.client_honorific,
                        &d.client_postal_code,
                        &d.client_address1,
                        &d.client_address2,
                        &d.subject,
                        &d.valid_period,
                        &d.payment_due,
                        &d.notes,
                        &d.source_estimate_id,
                    ],
                )?;
                tx.execute("DELETE FROM document_items WHERE document_id=$1", &[&id])?;
                id
            }
            None => tx
                .query_one(
                    "INSERT INTO documents (kind, doc_number, issue_date, client_id, client_name,
                        client_honorific, client_postal_code, client_address1, client_address2,
                        subject, valid_period, payment_due, notes, source_estimate_id)
                     VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14) RETURNING id",
                    &[
                        &d.kind.as_db(),
                        &d.doc_number,
                        &d.issue_date,
                        &d.client_id,
                        &d.client_name,
                        &d.client_honorific,
                        &d.client_postal_code,
                        &d.client_address1,
                        &d.client_address2,
                        &d.subject,
                        &d.valid_period,
                        &d.payment_due,
                        &d.notes,
                        &d.source_estimate_id,
                    ],
                )?
                .get(0),
        };
        for (pos, it) in d.items.iter().enumerate() {
            tx.execute(
                "INSERT INTO document_items (document_id, position, description, quantity, unit, unit_price, tax_rate)
                 VALUES ($1,$2,$3,$4,$5,$6,$7)",
                &[&id, &(pos as i32), &it.description, &it.quantity, &it.unit, &it.unit_price, &it.tax_rate],
            )?;
        }
        tx.commit()?;
        d.id = Some(id);
        Ok(id)
    }

    pub fn delete_document(&mut self, id: i32) -> Result<()> {
        self.conn.execute("DELETE FROM documents WHERE id=$1", &[&id])?;
        Ok(())
    }
}

fn row_to_item(r: &Row) -> Item {
    Item { description: r.get(0), quantity: r.get(1), unit: r.get(2), unit_price: r.get(3), tax_rate: r.get(4) }
}

#[cfg(test)]
mod tests {
    use super::redact_password;

    #[test]
    fn redacts_password_in_both_formats() {
        assert_eq!(
            redact_password("host=127.0.0.1 port=55432 user=app password=s3cret dbname=x"),
            "host=127.0.0.1 port=55432 user=app password=*** dbname=x"
        );
        assert_eq!(redact_password("postgres://app:s3cret@localhost:5432/x"), "postgres://app:***@localhost:5432/x");
        assert_eq!(redact_password("postgres://localhost/x"), "postgres://localhost/x");
    }
}
