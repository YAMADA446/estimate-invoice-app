//! 見積書・請求書のドメインモデルと金額計算。

use chrono::{Datelike, NaiveDate};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocKind {
    Estimate,
    Invoice,
}

impl DocKind {
    pub fn as_db(self) -> &'static str {
        match self {
            DocKind::Estimate => "estimate",
            DocKind::Invoice => "invoice",
        }
    }

    pub fn from_db(s: &str) -> Self {
        if s == "invoice" { DocKind::Invoice } else { DocKind::Estimate }
    }

    pub fn label(self) -> &'static str {
        match self {
            DocKind::Estimate => "見積書",
            DocKind::Invoice => "請求書",
        }
    }

    pub fn number_prefix(self) -> &'static str {
        match self {
            DocKind::Estimate => "EST",
            DocKind::Invoice => "INV",
        }
    }
}

/// 明細行。金額はすべて円（整数）で扱う。
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub description: String,
    pub quantity: f64,
    pub unit: String,
    pub unit_price: i64,
    /// 10 または 8（8 は軽減税率）
    pub tax_rate: i32,
}

impl Default for Item {
    fn default() -> Self {
        Self { description: String::new(), quantity: 1.0, unit: "月".into(), unit_price: 0, tax_rate: 10 }
    }
}

impl Item {
    /// 税抜金額（数量×単価、1円未満四捨五入）
    pub fn amount(&self) -> i64 {
        (self.quantity * self.unit_price as f64).round() as i64
    }

    pub fn is_reduced(&self) -> bool {
        self.tax_rate == 8
    }
}

/// 発行者（自分・自社）情報
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Profile {
    pub name: String,
    pub postal_code: String,
    pub address1: String,
    pub address2: String,
    pub registration_number: String,
    pub tel: String,
    /// 振込先（複数行可）
    pub bank_info: String,
    /// 印影に表示する文字（空なら印影なし）
    pub seal_text: String,
    /// 番号の末尾に付ける記号（例: "Y" → EST-20260918-Y1）
    pub number_suffix: String,
    /// 超過・控除精算行の単価（円/h）
    pub overtime_rate: i64,
    pub estimate_notes: String,
    pub invoice_notes: String,
    /// 新規の請求書の件名（`{年}` `{月}` などの差し込み可。[`fill_date_placeholders`] を参照）
    pub invoice_subject: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Client {
    pub id: Option<i32>,
    pub name: String,
    pub honorific: String,
    pub postal_code: String,
    pub address1: String,
    pub address2: String,
    /// 既定の注文番号（契約期間中に同じ番号を使う取引先向け。帳票で選んだときに写す）
    pub default_order_number: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Document {
    pub id: Option<i32>,
    pub kind: DocKind,
    pub doc_number: String,
    pub issue_date: NaiveDate,
    pub client_id: Option<i32>,
    pub client_name: String,
    pub client_honorific: String,
    pub client_postal_code: String,
    pub client_address1: String,
    pub client_address2: String,
    /// 件名（請求書）
    pub subject: String,
    /// 注文番号（取引先の発注番号）。空なら PDF に印字しない
    pub order_number: String,
    /// 有効期限（見積書、自由記述）
    pub valid_period: String,
    /// お支払い期限（請求書）
    pub payment_due: Option<NaiveDate>,
    pub notes: String,
    pub source_estimate_id: Option<i32>,
    pub items: Vec<Item>,
}

impl Document {
    pub fn new(kind: DocKind, today: NaiveDate, profile: &Profile) -> Self {
        Self {
            id: None,
            kind,
            doc_number: String::new(),
            issue_date: today,
            client_id: None,
            client_name: String::new(),
            client_honorific: "御中".into(),
            client_postal_code: String::new(),
            client_address1: String::new(),
            client_address2: String::new(),
            subject: match kind {
                DocKind::Invoice => profile.invoice_subject.clone(),
                DocKind::Estimate => String::new(),
            },
            order_number: String::new(),
            valid_period: "御見積後1ヶ月".into(),
            payment_due: match kind {
                DocKind::Invoice => Some(end_of_next_month(today)),
                DocKind::Estimate => None,
            },
            notes: match kind {
                DocKind::Estimate => profile.estimate_notes.clone(),
                DocKind::Invoice => profile.invoice_notes.clone(),
            },
            source_estimate_id: None,
            items: vec![Item::default()],
        }
    }

    /// 取引先を宛先に反映する。注文番号は、未入力のときと別の取引先に変えたときだけ既定値にする
    /// （同じ取引先を選び直しても、入力済みの番号は消さない）。
    pub fn apply_client(&mut self, c: &Client) {
        let other_client = !self.client_name.is_empty() && self.client_id != c.id;
        if self.order_number.trim().is_empty() || other_client {
            self.order_number = c.default_order_number.clone();
        }
        self.client_id = c.id;
        self.client_name = c.name.clone();
        self.client_honorific = c.honorific.clone();
        self.client_postal_code = c.postal_code.clone();
        self.client_address1 = c.address1.clone();
        self.client_address2 = c.address2.clone();
    }

    /// 注文番号が空なら、宛先の取引先の既定値で補う（複製・請求書の作成で使う）。
    /// 入力済みの番号は変えない。取引先が未選択・削除済みのときや、既定値も空のときは空のまま。
    pub fn fill_blank_order_number(&mut self, clients: &[Client]) {
        if !self.order_number.trim().is_empty() || self.client_id.is_none() {
            return;
        }
        if let Some(c) = clients.iter().find(|c| c.id == self.client_id) {
            self.order_number = c.default_order_number.clone();
        }
    }

    /// 見積書から請求書を作る（明細・宛先・注文番号を引き継ぐ）
    pub fn to_invoice(&self, today: NaiveDate, profile: &Profile) -> Self {
        let mut inv = Document::new(DocKind::Invoice, today, profile);
        inv.client_id = self.client_id;
        inv.client_name = self.client_name.clone();
        inv.client_honorific = self.client_honorific.clone();
        inv.client_postal_code = self.client_postal_code.clone();
        inv.client_address1 = self.client_address1.clone();
        inv.client_address2 = self.client_address2.clone();
        inv.order_number = self.order_number.clone();
        inv.items = self.items.clone();
        inv.source_estimate_id = self.id;
        inv
    }

    /// 番号・ID を外した複製（翌月分の作成などに使う）
    pub fn duplicate(&self, today: NaiveDate) -> Self {
        let mut d = self.clone();
        d.id = None;
        d.doc_number.clear();
        d.issue_date = today;
        if d.kind == DocKind::Invoice {
            d.payment_due = Some(end_of_next_month(today));
        }
        d
    }

    pub fn totals(&self) -> Totals {
        Totals::compute(&self.items)
    }

    /// 件名・品名の差し込み（`{年}` `{月}` など）を発行日で置き換える
    pub fn fill(&self, text: &str) -> String {
        fill_date_placeholders(text, self.issue_date)
    }
}

/// 件名・品名で使える差し込み。説明は画面にも表示する。
pub const PLACEHOLDER_HELP: &str =
    "{年} {月} {日}（発行日）、{前月の年} {前月}、{翌月の年} {翌月} が使えます。例: {年}年{月}月分業務委託作業請求書";

/// 差し込みを日付で置き換える。発行日が 2026-12-25 なら
/// `{年}`→2026、`{月}`→12、`{日}`→25、`{前月の年}`→2026、`{前月}`→11、`{翌月の年}`→2027、`{翌月}`→1。
/// 知らない `{…}` はそのまま残す。
pub fn fill_date_placeholders(text: &str, date: NaiveDate) -> String {
    if !text.contains('{') {
        return text.to_string();
    }
    let prev = date.with_day(1).and_then(|d| d.pred_opt()).unwrap_or(date);
    let next = end_of_next_month(date);
    let pairs = [
        ("{年}", date.year()),
        ("{月}", date.month() as i32),
        ("{日}", date.day() as i32),
        ("{前月の年}", prev.year()),
        ("{前月}", prev.month() as i32),
        ("{翌月の年}", next.year()),
        ("{翌月}", next.month() as i32),
    ];
    let mut out = text.to_string();
    for (key, value) in pairs {
        out = out.replace(key, &value.to_string());
    }
    out
}

/// 税率ごとの集計。消費税は税率ごとに 1 回だけ端数処理（切り捨て）する（インボイス制度の要件）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Totals {
    pub subtotal_10: i64,
    pub tax_10: i64,
    pub subtotal_8: i64,
    pub tax_8: i64,
}

impl Totals {
    pub fn compute(items: &[Item]) -> Self {
        let subtotal_10: i64 = items.iter().filter(|i| !i.is_reduced()).map(Item::amount).sum();
        let subtotal_8: i64 = items.iter().filter(|i| i.is_reduced()).map(Item::amount).sum();
        Self {
            subtotal_10,
            tax_10: floor_div(subtotal_10 * 10, 100),
            subtotal_8,
            tax_8: floor_div(subtotal_8 * 8, 100),
        }
    }

    pub fn subtotal(&self) -> i64 {
        self.subtotal_10 + self.subtotal_8
    }

    pub fn tax(&self) -> i64 {
        self.tax_10 + self.tax_8
    }

    pub fn total(&self) -> i64 {
        self.subtotal() + self.tax()
    }
}

fn floor_div(a: i64, b: i64) -> i64 {
    a.div_euclid(b)
}

/// 翌月末日（「月末締め翌月末日払い」の既定値）
pub fn end_of_next_month(d: NaiveDate) -> NaiveDate {
    let (y, m) = if d.month() == 12 { (d.year() + 1, 1) } else { (d.year(), d.month() + 1) };
    let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
    NaiveDate::from_ymd_opt(ny, nm, 1).unwrap().pred_opt().unwrap()
}

/// 1234567 → "1,234,567"
pub fn comma(n: i64) -> String {
    let s = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}

pub fn yen(n: i64) -> String {
    format!("¥{}", comma(n))
}

/// 数量表示（整数なら小数点なし）
pub fn qty(q: f64) -> String {
    if q.fract() == 0.0 {
        format!("{}", q as i64)
    } else {
        let s = format!("{q:.2}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

pub fn jp_date(d: NaiveDate) -> String {
    format!("{}年{}月{}日", d.year(), d.month(), d.day())
}

/// 番号を組み立てる: EST-20260918-Y1
pub fn build_number(kind: DocKind, date: NaiveDate, suffix: &str, seq: i64) -> String {
    format!("{}-{}-{}{}", kind.number_prefix(), date.format("%Y%m%d"), suffix, seq)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(price: i64, rate: i32) -> Item {
        Item { unit_price: price, tax_rate: rate, ..Item::default() }
    }

    #[test]
    fn estimate_sample_totals() {
        // 見本の見積書: 500,000 × 2ヶ月
        let t = Totals::compute(&[item(500_000, 10), item(500_000, 10)]);
        assert_eq!(t.subtotal(), 1_000_000);
        assert_eq!(t.tax(), 100_000);
        assert_eq!(t.total(), 1_100_000);
    }

    #[test]
    fn invoice_sample_totals() {
        let t = Totals::compute(&[item(500_000, 10)]);
        assert_eq!((t.subtotal(), t.tax(), t.total()), (500_000, 50_000, 550_000));
    }

    #[test]
    fn tax_is_rounded_down_once_per_rate() {
        let t = Totals::compute(&[item(999, 10), item(999, 10), item(105, 8)]);
        assert_eq!(t.tax_10, 199); // 1998 * 0.1 = 199.8 → 199
        assert_eq!(t.tax_8, 8); // 105 * 0.08 = 8.4 → 8
    }

    #[test]
    fn hourly_overtime_line() {
        let i = Item { quantity: 12.5, unit: "h".into(), unit_price: 3_000, ..Item::default() };
        assert_eq!(i.amount(), 37_500);
    }

    #[test]
    fn half_yen_rounds_up() {
        // 0.5h × 3,001 = 1,500.5 → 1,501（偶数丸めの 1,500 ではない）
        let i = Item { quantity: 0.5, unit: "h".into(), unit_price: 3_001, ..Item::default() };
        assert_eq!(i.amount(), 1_501);
        let t = Totals::compute(&[i]);
        assert_eq!((t.subtotal(), t.tax(), t.total()), (1_501, 150, 1_651));
    }

    #[test]
    fn date_placeholders() {
        let d = NaiveDate::from_ymd_opt(2026, 10, 30).unwrap();
        assert_eq!(fill_date_placeholders("{年}年{月}月分業務委託作業請求書", d), "2026年10月分業務委託作業請求書");
        assert_eq!(
            fill_date_placeholders("{前月の年}/{前月}〜{翌月の年}/{翌月}（{日}日）", d),
            "2026/9〜2026/11（30日）"
        );
        // 年をまたぐ
        let jan = NaiveDate::from_ymd_opt(2027, 1, 10).unwrap();
        assert_eq!(fill_date_placeholders("{前月の年}年{前月}月分", jan), "2026年12月分");
        let dec = NaiveDate::from_ymd_opt(2026, 12, 25).unwrap();
        assert_eq!(fill_date_placeholders("{翌月の年}年{翌月}月", dec), "2027年1月");
        // 差し込みがない・知らない差し込みはそのまま
        assert_eq!(fill_date_placeholders("業務委託料", d), "業務委託料");
        assert_eq!(fill_date_placeholders("{不明}{月}", d), "{不明}10");
    }

    #[test]
    fn new_invoice_uses_subject_template_and_duplicate_keeps_it() {
        let profile =
            Profile { invoice_subject: "{年}年{月}月分業務委託作業請求書".into(), ..Profile::default() };
        let inv = Document::new(DocKind::Invoice, NaiveDate::from_ymd_opt(2026, 10, 30).unwrap(), &profile);
        assert_eq!(inv.fill(&inv.subject), "2026年10月分業務委託作業請求書");
        let next = inv.duplicate(NaiveDate::from_ymd_opt(2026, 11, 30).unwrap());
        assert_eq!(next.subject, inv.subject);
        assert_eq!(next.fill(&next.subject), "2026年11月分業務委託作業請求書");
        let est = Document::new(DocKind::Estimate, NaiveDate::from_ymd_opt(2026, 10, 30).unwrap(), &profile);
        assert!(est.subject.is_empty());
    }

    #[test]
    fn order_number_is_inherited_by_invoice_and_duplicate() {
        let profile = Profile::default();
        let day = NaiveDate::from_ymd_opt(2026, 10, 30).unwrap();
        let mut est = Document::new(DocKind::Estimate, day, &profile);
        assert!(est.order_number.is_empty());
        est.order_number = "PO-SAMPLE-001".into();
        let inv = est.to_invoice(day, &profile);
        assert_eq!(inv.order_number, "PO-SAMPLE-001");
        assert_eq!(inv.duplicate(day).order_number, "PO-SAMPLE-001");
    }

    #[test]
    fn applying_a_client_sets_its_default_order_number() {
        let client = |id, name: &str, number: &str| Client {
            id: Some(id),
            name: name.into(),
            default_order_number: number.into(),
            ..Client::default()
        };
        let a = client(1, "株式会社サンプル", "PO-SAMPLE-001");
        let b = client(2, "株式会社見本", "");
        let day = NaiveDate::from_ymd_opt(2026, 10, 30).unwrap();
        let mut d = Document::new(DocKind::Invoice, day, &Profile::default());
        d.apply_client(&a);
        assert_eq!(d.order_number, "PO-SAMPLE-001");
        // 手で直した番号は、同じ取引先を選び直しても残る
        d.order_number = "PO-SAMPLE-002".into();
        d.apply_client(&a);
        assert_eq!(d.order_number, "PO-SAMPLE-002");
        // 別の取引先に変えたら、前の取引先の番号は残さない
        d.apply_client(&b);
        assert_eq!(d.order_number, "");
        // 取引先より先に入力した番号は残る
        let mut d = Document::new(DocKind::Invoice, day, &Profile::default());
        d.order_number = "PO-SAMPLE-003".into();
        d.apply_client(&a);
        assert_eq!(d.order_number, "PO-SAMPLE-003");
    }

    #[test]
    fn blank_order_number_is_filled_from_the_client_default() {
        let client = |id, number: &str| Client {
            id: Some(id),
            name: "株式会社サンプル".into(),
            default_order_number: number.into(),
            ..Client::default()
        };
        let clients = [client(1, "PO-SAMPLE-001"), client(2, "")];
        let day = NaiveDate::from_ymd_opt(2026, 10, 30).unwrap();
        let filled = |client_id, number: &str| {
            let mut d = Document::new(DocKind::Invoice, day, &Profile::default());
            d.client_id = client_id;
            d.order_number = number.into();
            d.fill_blank_order_number(&clients);
            d.order_number
        };
        assert_eq!(filled(Some(1), ""), "PO-SAMPLE-001");
        assert_eq!(filled(Some(1), "PO-SAMPLE-002"), "PO-SAMPLE-002", "元の値を優先する");
        assert_eq!(filled(Some(2), ""), "", "既定値も空なら空のまま");
        assert_eq!(filled(None, ""), "", "取引先が未選択");
        assert_eq!(filled(Some(9), ""), "", "取引先が見つからない");
    }

    #[test]
    fn helpers() {
        assert_eq!(comma(1_100_000), "1,100,000");
        assert_eq!(comma(0), "0");
        assert_eq!(qty(12.5), "12.5");
        assert_eq!(qty(1.0), "1");
        let d = NaiveDate::from_ymd_opt(2026, 10, 30).unwrap();
        assert_eq!(end_of_next_month(d), NaiveDate::from_ymd_opt(2026, 11, 30).unwrap());
        let d = NaiveDate::from_ymd_opt(2026, 12, 15).unwrap();
        assert_eq!(end_of_next_month(d), NaiveDate::from_ymd_opt(2027, 1, 31).unwrap());
        assert_eq!(
            build_number(DocKind::Estimate, NaiveDate::from_ymd_opt(2026, 9, 18).unwrap(), "Y", 1),
            "EST-20260918-Y1"
        );
    }
}
