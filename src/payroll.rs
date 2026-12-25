//! 専従者給与の年末調整（令和8年分）のモデルと計算。
//!
//! 計算は国税庁「令和8年分 年末調整のしかた」と「電子計算機等による年末調整」に基づく。
//! <https://www.nta.go.jp/publication/pamph/gensen/nencho2026/01.htm>
//!
//! 税額表・控除額は年ごとに変わる。対応年を増やすときは、その年の資料を確認してから
//! [`YEAR`] に依存している関数（`salary_income` `basic_deduction` など）を年で分ける。
//!
//! 対象外（入力欄も持たない）: 配偶者控除・扶養控除・特定親族特別控除、住宅借入金等特別控除、
//! 前職の給与の通算、年の中途の退職、乙欄。

// 控除額の表は「○円以下」の形のまま上から順に書くほうが、国税庁の表と見比べやすい
#![allow(clippy::match_overlapping_arm)]

use anyhow::{Result, bail};
use chrono::{Datelike, NaiveDate};

/// 対応している年分（令和8年）
pub const YEAR: i32 = 2026;

/// 賞与の行数の上限（源泉徴収簿の賞与欄に合わせる）
pub const MAX_BONUSES: usize = 3;

/// 月額表の甲欄・扶養親族等 0 人で税額が 0 円になる上限（社会保険料等控除後の金額がこの額未満。令和8年分）
pub const MONTHLY_TAX_FREE_LIMIT: i64 = 105_000;

/// 1 回分の支給
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Payment {
    pub pay_date: Option<NaiveDate>,
    /// 総支給金額
    pub amount: i64,
    /// 給与から差し引いた社会保険料
    pub social_insurance: i64,
    /// 源泉徴収した税額（算出税額）
    pub tax: i64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Disability {
    #[default]
    None,
    General,
    Special,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SingleStatus {
    #[default]
    None,
    Widow,
    SingleParent,
}

impl Disability {
    pub const ALL: [Self; 3] = [Self::None, Self::General, Self::Special];

    pub fn as_db(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::General => "general",
            Self::Special => "special",
        }
    }

    pub fn from_db(s: &str) -> Self {
        Self::ALL.into_iter().find(|v| v.as_db() == s).unwrap_or_default()
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "該当なし",
            Self::General => "一般の障害者",
            Self::Special => "特別障害者",
        }
    }
}

impl SingleStatus {
    pub const ALL: [Self; 3] = [Self::None, Self::Widow, Self::SingleParent];

    pub fn as_db(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Widow => "widow",
            Self::SingleParent => "single_parent",
        }
    }

    pub fn from_db(s: &str) -> Self {
        Self::ALL.into_iter().find(|v| v.as_db() == s).unwrap_or_default()
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "該当なし",
            Self::Widow => "寡婦",
            Self::SingleParent => "ひとり親",
        }
    }
}

/// 受給者 1 人・1 年分の給与と、年末調整の申告内容
#[derive(Debug, Clone, PartialEq)]
pub struct WageRecord {
    pub id: Option<i32>,
    pub year: i32,
    pub name: String,
    pub kana: String,
    /// 翌年 1 月 1 日現在の住所
    pub address: String,
    pub birth_date: Option<NaiveDate>,
    pub job_title: String,
    /// 年の中途で就職した（専従者になった）ときだけ入れる
    pub hire_date: Option<NaiveDate>,
    /// 1 月〜12 月（常に 12 行）
    pub salaries: Vec<Payment>,
    pub bonuses: Vec<Payment>,

    /// 申告による社会保険料（国民健康保険・国民年金など、本人が払ったもの）
    pub declared_social_insurance: i64,
    /// 上のうち国民年金保険料等
    pub national_pension: i64,
    /// 申告による小規模企業共済等掛金（iDeCo を含む）
    pub mutual_aid: i64,
    pub life_new: i64,
    pub life_old: i64,
    pub medical_care: i64,
    pub pension_new: i64,
    pub pension_old: i64,
    pub earthquake: i64,
    pub old_long_term: i64,
    /// 給与以外の所得の見積額（合計所得金額の判定に使う）
    pub other_income: i64,

    pub disability: Disability,
    pub single_status: SingleStatus,
    pub working_student: bool,
    /// 源泉徴収票の摘要
    pub remarks: String,
}

impl Default for WageRecord {
    fn default() -> Self {
        Self {
            id: None,
            year: YEAR,
            name: String::new(),
            kana: String::new(),
            address: String::new(),
            birth_date: None,
            job_title: String::new(),
            hire_date: None,
            salaries: vec![Payment::default(); 12],
            bonuses: vec![],
            declared_social_insurance: 0,
            national_pension: 0,
            mutual_aid: 0,
            life_new: 0,
            life_old: 0,
            medical_care: 0,
            pension_new: 0,
            pension_old: 0,
            earthquake: 0,
            old_long_term: 0,
            other_income: 0,
            disability: Disability::None,
            single_status: SingleStatus::None,
            working_student: false,
            remarks: String::new(),
        }
    }
}

/// 支給の合計（給料・賞与それぞれ）
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PaySum {
    pub amount: i64,
    pub social_insurance: i64,
    pub tax: i64,
}

fn sum_payments(list: &[Payment]) -> PaySum {
    list.iter().fold(PaySum::default(), |s, p| PaySum {
        amount: s.amount + p.amount,
        social_insurance: s.social_insurance + p.social_insurance,
        tax: s.tax + p.tax,
    })
}

/// 年末調整の計算結果。コメントの丸数字は源泉徴収簿の欄。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct YearEnd {
    pub salary: PaySum,
    pub bonus: PaySum,
    /// ⑦ 給与の総額
    pub gross: i64,
    /// ⑧ 徴収税額の合計
    pub withheld: i64,
    /// ⑨ 給与所得控除後の給与等の金額
    pub salary_income: i64,
    /// ⑩ 所得金額調整控除額
    pub income_adjustment: i64,
    /// ⑪ 給与所得控除後の給与等の金額（調整控除後）
    pub adjusted_income: i64,
    /// ⑫ 給与等からの社会保険料控除分
    pub deducted_social: i64,
    /// ⑬ 申告による社会保険料
    pub declared_social: i64,
    /// ⑭ 申告による小規模企業共済等掛金
    pub mutual_aid: i64,
    /// ⑮
    pub life: i64,
    /// ⑯
    pub earthquake: i64,
    /// ⑲ 障害者等の控除額の合計額（扶養控除は対象外なので本人分のみ）
    pub personal: i64,
    /// 実際に控除を適用した本人の区分（所得要件を満たさないものは外れる）
    pub single_status: SingleStatus,
    pub working_student: bool,
    /// ⑳
    pub basic: i64,
    /// ㉑ 所得控除額の合計額
    pub deductions: i64,
    /// ㉒ 差引課税給与所得金額（1,000 円未満切捨て）
    pub taxable: i64,
    /// ㉓ 算出所得税額（㉕ 年調所得税額も同額。住宅借入金等特別控除は対象外）
    pub income_tax: i64,
    /// ㉖ 年調年税額（復興特別所得税を含む。100 円未満切捨て）
    pub annual_tax: i64,
}

impl YearEnd {
    /// ㉗ 差引超過額又は不足額（㉖−⑧）。負なら超過（還付）、正なら不足（徴収）。
    pub fn settlement(&self) -> i64 {
        self.annual_tax - self.withheld
    }

    /// 源泉徴収票の「社会保険料等の金額」（⑫＋⑬＋⑭）
    pub fn social_total(&self) -> i64 {
        self.deducted_social + self.declared_social + self.mutual_aid
    }
}

/// 納付書（所得税徴収高計算書・納期の特例分）に転記する半年分の金額
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HalfYear {
    /// 各月の実人員の合計
    pub people: i64,
    pub salary: i64,
    pub salary_tax: i64,
    pub bonus_people: i64,
    pub bonus: i64,
    pub bonus_tax: i64,
    /// 年末調整による不足税額
    pub shortage: i64,
    /// 年末調整による超過税額（この期間の税額から差し引ける分まで）
    pub excess: i64,
    /// 差し引ききれず翌年に繰り越す超過額
    pub carry_over: i64,
}

impl HalfYear {
    /// 本税
    pub fn payable(&self) -> i64 {
        self.salary_tax + self.bonus_tax + self.shortage - self.excess
    }
}

impl WageRecord {
    pub fn compute(&self) -> Result<YearEnd> {
        if self.year != YEAR {
            bail!("{YEAR}年分のみに対応しています（このデータは {}年分）", self.year);
        }
        let salary = sum_payments(&self.salaries);
        let bonus = sum_payments(&self.bonuses);
        let gross = salary.amount + bonus.amount;
        if gross > 20_000_000 {
            bail!("給与の総額が 2,000 万円を超えるため、年末調整の対象になりません（本人の確定申告が必要です）");
        }
        let salary_income = salary_income(gross);
        // 扶養親族は対象外なので、所得金額調整控除の要件は「本人が特別障害者」だけを見る
        let income_adjustment = if self.disability == Disability::Special { income_adjustment(gross) } else { 0 };
        let adjusted_income = salary_income - income_adjustment;
        let total_income = adjusted_income + self.other_income;

        let single_status = if total_income <= 5_000_000 { self.single_status } else { SingleStatus::None };
        let working_student = self.working_student && total_income <= 890_000;
        let personal = match self.disability {
            Disability::None => 0,
            Disability::General => 270_000,
            Disability::Special => 400_000,
        } + match single_status {
            SingleStatus::None => 0,
            SingleStatus::Widow => 270_000,
            SingleStatus::SingleParent => 350_000,
        } + if working_student { 270_000 } else { 0 };

        let deducted_social = salary.social_insurance + bonus.social_insurance;
        let life = life_insurance_deduction(
            self.life_new,
            self.life_old,
            self.medical_care,
            self.pension_new,
            self.pension_old,
        );
        let earthquake = earthquake_deduction(self.earthquake, self.old_long_term);
        let basic = basic_deduction(total_income);
        let deductions =
            deducted_social + self.declared_social_insurance + self.mutual_aid + life + earthquake + personal + basic;
        let taxable = (adjusted_income - deductions).max(0) / 1_000 * 1_000;
        if taxable > 18_050_000 {
            bail!("課税給与所得金額が 1,805 万円を超えるため、年末調整の対象になりません");
        }
        let income_tax = income_tax(taxable);
        Ok(YearEnd {
            salary,
            bonus,
            gross,
            withheld: salary.tax + bonus.tax,
            salary_income,
            income_adjustment,
            adjusted_income,
            deducted_social,
            declared_social: self.declared_social_insurance,
            mutual_aid: self.mutual_aid,
            life,
            earthquake,
            personal,
            single_status,
            working_student,
            basic,
            deductions,
            taxable,
            income_tax,
            annual_tax: income_tax * 1_021 / 1_000 / 100 * 100,
        })
    }

    /// 過不足を精算する「本年最後に支払う給与」。(賞与か, 行番号)
    pub fn last_payment(&self) -> Option<(bool, usize)> {
        let salaries = self.salaries.iter().enumerate().map(|(i, p)| (false, i, p));
        let bonuses = self.bonuses.iter().enumerate().map(|(i, p)| (true, i, p));
        salaries
            .chain(bonuses)
            .filter(|(_, _, p)| p.amount > 0)
            // 支給日がない給料はその月の末日扱い（月だけで比べる）
            .max_by_key(|&(is_bonus, i, p)| (pay_month(is_bonus, i, p), p.pay_date))
            .map(|(is_bonus, i, _)| (is_bonus, i))
    }

    /// 納付書（納期の特例分）の転記用。[1〜6月, 7〜12月]
    pub fn half_years(&self, settlement: i64) -> [HalfYear; 2] {
        let mut halves = [HalfYear::default(); 2];
        for (i, p) in self.salaries.iter().enumerate().filter(|(_, p)| p.amount > 0) {
            let h = &mut halves[usize::from(pay_month(false, i, p) > 6)];
            h.people += 1;
            h.salary += p.amount;
            h.salary_tax += p.tax;
        }
        for (i, p) in self.bonuses.iter().enumerate().filter(|(_, p)| p.amount > 0) {
            let h = &mut halves[usize::from(pay_month(true, i, p) > 6)];
            h.bonus_people += 1;
            h.bonus += p.amount;
            h.bonus_tax += p.tax;
        }
        let h = &mut halves[1];
        if settlement >= 0 {
            h.shortage = settlement;
        } else {
            h.excess = (-settlement).min(h.salary_tax + h.bonus_tax);
            h.carry_over = -settlement - h.excess;
        }
        halves
    }

    /// 入力もれ・確認が必要な点（出力は止めない）
    pub fn warnings(&self) -> Vec<String> {
        let mut w = Vec::new();
        for (value, label) in [(&self.name, "氏名"), (&self.kana, "フリガナ"), (&self.address, "住所")] {
            if value.trim().is_empty() {
                w.push(format!("{label}が未入力です"));
            }
        }
        if self.birth_date.is_none() {
            w.push("生年月日が未入力です".into());
        }
        if self.hire_date.is_some_and(|d| d.year() != self.year) {
            w.push(format!("中途就職日は {}年中に就職したときだけ入力してください", self.year));
        }
        if self.salaries.iter().chain(&self.bonuses).all(|p| p.amount == 0) {
            w.push("支給額が入力されていません".into());
        }
        let rows = self
            .salaries
            .iter()
            .enumerate()
            .map(|(i, p)| (format!("{}月", i + 1), p))
            .chain(self.bonuses.iter().enumerate().map(|(i, p)| (format!("賞与{}", i + 1), p)));
        for (label, p) in rows {
            if p.amount == 0 {
                if p.social_insurance != 0 || p.tax != 0 {
                    w.push(format!("{label}: 支給額が 0 円なのに社会保険料・税額が入っています"));
                }
                continue;
            }
            match p.pay_date {
                None => w.push(format!("{label}: 支給日が未入力です")),
                Some(d) if d.year() != self.year => {
                    w.push(format!(
                        "{label}: 支給日が {}年ではありません（支給日の属する年の給与になります）",
                        self.year
                    ));
                }
                Some(_) => {}
            }
            if p.social_insurance + p.tax > p.amount {
                w.push(format!("{label}: 社会保険料と税額の合計が支給額を超えています"));
            }
        }
        for (i, p) in self.salaries.iter().enumerate() {
            if p.tax == 0 && p.amount - p.social_insurance >= MONTHLY_TAX_FREE_LIMIT {
                w.push(format!(
                    "{}月: 社会保険料控除後が 105,000 円以上なのに税額が 0 円です。源泉徴収税額表（月額表・甲欄）を確認してください",
                    i + 1
                ));
            }
        }
        if self.national_pension > self.declared_social_insurance {
            w.push("「うち国民年金」が申告による社会保険料の合計を超えています".into());
        }
        if let Ok(y) = self.compute() {
            if self.single_status != y.single_status {
                w.push(format!(
                    "合計所得が 500 万円を超えるため、{}の控除は適用していません",
                    self.single_status.label()
                ));
            }
            if self.working_student && !y.working_student {
                w.push("合計所得が 89 万円を超えるため、勤労学生控除は適用していません".into());
            }
        }
        w
    }

    /// 未成年者欄（平成21年1月3日以後に生まれた人）
    pub fn is_minor(&self) -> bool {
        self.birth_date >= NaiveDate::from_ymd_opt(2009, 1, 3) && self.birth_date.is_some()
    }
}

/// 支給日の月。支給日がなければ給料は行の月、賞与は 12 月とみなす。
fn pay_month(is_bonus: bool, index: usize, p: &Payment) -> u32 {
    p.pay_date.map(|d| d.month()).unwrap_or(if is_bonus { 12 } else { index as u32 + 1 })
}

// ---------------------------------------------------------------- 令和8年分の計算表

/// 給与所得控除後の給与等の金額（令和8年分。1 円未満切捨て）
pub fn salary_income(gross: i64) -> i64 {
    // 220 万円以上 660 万円未満は 4,000 円刻みの下限に置き換える（年調給与額）
    let a = if (2_200_000..6_600_000).contains(&gross) { gross - (gross - 2_200_000) % 4_000 } else { gross };
    match a {
        ..741_000 => 0,
        741_000..2_191_000 => a - 740_000,
        2_191_000..2_193_000 => 1_451_000,
        2_193_000..2_196_000 => 1_453_000,
        2_196_000..2_200_000 => 1_456_000,
        2_200_000..3_600_000 => a * 70 / 100 - 80_000,
        3_600_000..6_600_000 => a * 80 / 100 - 440_000,
        6_600_000..8_500_000 => a * 90 / 100 - 1_100_000,
        _ => a - 1_950_000,
    }
}

/// 所得金額調整控除額（1 円未満切上げ、最高 15 万円）
fn income_adjustment(gross: i64) -> i64 {
    div_ceil((gross.min(10_000_000) - 8_500_000).max(0), 10)
}

/// 基礎控除額（令和8年分）
pub fn basic_deduction(total_income: i64) -> i64 {
    match total_income {
        ..=4_890_000 => 1_040_000,
        ..=6_550_000 => 670_000,
        ..=23_500_000 => 620_000,
        ..=24_000_000 => 480_000,
        ..=24_500_000 => 320_000,
        ..=25_000_000 => 160_000,
        _ => 0,
    }
}

/// 算出所得税額の速算表（taxable は 1,000 円未満切捨て済み）
fn income_tax(taxable: i64) -> i64 {
    let (rate, minus) = match taxable {
        ..=1_950_000 => (5, 0),
        ..=3_300_000 => (10, 97_500),
        ..=6_950_000 => (20, 427_500),
        ..=9_000_000 => (23, 636_000),
        ..=18_000_000 => (33, 1_536_000),
        _ => (40, 2_796_000),
    };
    taxable * rate / 100 - minus
}

/// 生命保険料の控除額。23 歳未満の扶養親族がいる場合の特例は対象外。
pub fn life_insurance_deduction(life_new: i64, life_old: i64, medical: i64, pension_new: i64, pension_old: i64) -> i64 {
    // 計算式Ⅰ（新契約・介護医療）。1 円未満切上げ
    let new = |p: i64| match p {
        ..=20_000 => p,
        ..=40_000 => div_ceil(p, 2) + 10_000,
        ..=80_000 => div_ceil(p, 4) + 20_000,
        _ => 40_000,
    };
    // 計算式Ⅲ（旧契約）
    let old = |p: i64| match p {
        ..=25_000 => p,
        ..=50_000 => div_ceil(p, 2) + 12_500,
        ..=100_000 => div_ceil(p, 4) + 25_000,
        _ => 50_000,
    };
    // 新旧両方あるときは合計（最高 4 万円）と旧契約だけの金額の大きいほう
    let both = |n: i64, o: i64| (new(n) + old(o)).min(40_000).max(old(o));
    (both(life_new, life_old) + new(medical) + both(pension_new, pension_old)).min(120_000)
}

/// 地震保険料の控除額
pub fn earthquake_deduction(earthquake: i64, old_long_term: i64) -> i64 {
    let old = match old_long_term {
        ..=10_000 => old_long_term,
        ..=20_000 => div_ceil(old_long_term, 2) + 5_000,
        _ => 15_000,
    };
    (earthquake.min(50_000) + old).min(50_000)
}

/// 正の数の切上げ除算
fn div_ceil(a: i64, b: i64) -> i64 {
    (a + b - 1) / b
}

// ---------------------------------------------------------------- 書式・個人番号

/// 和暦（元号, 年）。1 年は数字の 1 のまま（様式の年の欄に書くため）
pub fn era(d: NaiveDate) -> (&'static str, i32) {
    let starts = [
        ("令和", 2019, 5, 1),
        ("平成", 1989, 1, 8),
        ("昭和", 1926, 12, 25),
        ("大正", 1912, 7, 30),
        ("明治", 1868, 1, 25),
    ];
    for (name, y, m, day) in starts {
        if (d.year(), d.month(), d.day()) >= (y, m, day) {
            return (name, d.year() - y + 1);
        }
    }
    ("", d.year())
}

/// 年分の表示（2026 → 8）
pub fn reiwa(year: i32) -> i32 {
    year - 2018
}

/// 個人番号。None の欄は空けて印刷する（手書き用）。
/// `WageRecord` には入れず、一覧の読み込みやデバッグ表示に番号が混ざらないようにする。
#[derive(Clone, Default, PartialEq, Eq)]
pub struct MyNumbers {
    /// 支払者（発行者本人）。すべての給与データで共通
    pub payer: Option<String>,
    /// 受給者（専従者）
    pub recipient: Option<String>,
}

/// 個人番号。空欄は None。桁数と検査用数字を確認し、数字 12 桁にそろえて返す。
pub fn parse_my_number(input: &str) -> Result<Option<String>> {
    let s: String = input
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .map(|c| match c {
            '０'..='９' => char::from(b'0' + (c as u32 - '０' as u32) as u8),
            _ => c,
        })
        .collect();
    if s.is_empty() {
        return Ok(None);
    }
    if s.len() != 12 || !s.bytes().all(|b| b.is_ascii_digit()) {
        bail!("個人番号は 12 桁の数字で入力してください");
    }
    let digits: Vec<u32> = s.bytes().map(|b| u32::from(b - b'0')).collect();
    // 検査用数字を除く 11 桁を下の桁から見て、重みは 2〜7, 2〜6
    let sum: u32 = digits[..11].iter().rev().zip([2, 3, 4, 5, 6, 7, 2, 3, 4, 5, 6]).map(|(d, q)| d * q).sum();
    let check = match sum % 11 {
        0 | 1 => 0,
        r => 11 - r,
    };
    if check != digits[11] {
        bail!("個人番号が正しくありません（検査用数字が一致しません）。入力し直してください");
    }
    Ok(Some(s))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(monthly: i64) -> WageRecord {
        let mut r = WageRecord {
            name: "見本　花子".into(),
            kana: "ミホン　ハナコ".into(),
            address: "東京都千代田区千代田一丁目1番1号".into(),
            birth_date: NaiveDate::from_ymd_opt(1980, 4, 1),
            ..WageRecord::default()
        };
        for (i, p) in r.salaries.iter_mut().enumerate() {
            p.amount = monthly;
            p.pay_date = NaiveDate::from_ymd_opt(YEAR, i as u32 + 1, 25);
        }
        r
    }

    #[test]
    fn salary_income_follows_the_2026_table() {
        // 「電子計算機等による年末調整」の区分の境目
        for (gross, expected) in [
            (0, 0),
            (740_999, 0),
            (741_000, 1_000),
            (2_190_999, 1_450_999),
            (2_191_000, 1_451_000),
            (2_193_000, 1_453_000),
            (2_196_000, 1_456_000),
            (2_199_999, 1_456_000),
            (2_200_000, 1_460_000),
            (3_599_999, 2_437_200),
            (3_600_000, 2_440_000),
            (6_599_999, 4_836_800),
            (6_600_000, 4_840_000),
            (8_500_000, 6_550_000),
        ] {
            assert_eq!(salary_income(gross), expected, "給与 {gross}");
        }
        // 手引の計算例: 5,310,000 → 年調給与額 5,308,000、7,654,321 → 5,788,888
        assert_eq!(salary_income(5_310_000), 5_308_000 * 80 / 100 - 440_000);
        assert_eq!(salary_income(7_654_321), 5_788_888);
        // 源泉徴収簿の記入例: 8,970,000 → 7,020,000
        assert_eq!(salary_income(8_970_000), 7_020_000);
    }

    #[test]
    fn official_examples_for_adjustment_and_tax() {
        assert_eq!(income_adjustment(8_765_432), 26_544);
        assert_eq!(income_adjustment(8_970_000), 47_000);
        assert_eq!(income_adjustment(12_000_000), 150_000);
        assert_eq!(income_adjustment(8_000_000), 0);
        assert_eq!(income_tax(2_696_000), 172_100);
        assert_eq!(income_tax(2_146_000), 117_100);
        assert_eq!(income_tax(1_950_000), 97_500);
    }

    #[test]
    fn basic_deduction_boundaries() {
        for (income, expected) in [
            (0, 1_040_000),
            (4_890_000, 1_040_000),
            (4_890_001, 670_000),
            (6_550_000, 670_000),
            (6_550_001, 620_000),
            (23_500_001, 480_000),
            (25_000_001, 0),
        ] {
            assert_eq!(basic_deduction(income), expected, "合計所得 {income}");
        }
    }

    #[test]
    fn small_family_salary_has_no_tax() {
        // 月 80,000 円 × 12 = 960,000 円 → 控除後 220,000 円、基礎控除 1,040,000 円で税額 0
        let y = record(80_000).compute().unwrap();
        assert_eq!((y.gross, y.adjusted_income, y.deductions), (960_000, 220_000, 1_040_000));
        assert_eq!((y.taxable, y.annual_tax, y.settlement()), (0, 0, 0));
    }

    #[test]
    fn withheld_tax_is_settled() {
        // 月 200,000 円 + 賞与 100,000 円 = 2,500,000 円 → 1,670,000 円
        let mut r = record(200_000);
        for p in &mut r.salaries {
            p.tax = 4_000;
        }
        r.bonuses.push(Payment {
            pay_date: NaiveDate::from_ymd_opt(YEAR, 12, 10),
            amount: 100_000,
            ..Payment::default()
        });
        r.declared_social_insurance = 200_000;
        r.national_pension = 150_000;
        r.life_new = 50_000;
        let y = r.compute().unwrap();
        assert_eq!(y.adjusted_income, 1_670_000);
        assert_eq!(y.life, 32_500);
        assert_eq!(y.deductions, 1_040_000 + 200_000 + 32_500);
        assert_eq!(y.taxable, 397_000); // 397,500 の 1,000 円未満切捨て
        assert_eq!(y.income_tax, 19_850);
        assert_eq!(y.annual_tax, 20_200); // 20,266.85 の 100 円未満切捨て
        assert_eq!(y.settlement(), 20_200 - 48_000);
        assert_eq!(r.last_payment(), Some((false, 11)));

        // 下期の納付: 税額 24,000 − 超過 27,800 → 24,000 まで差し引き、残りは翌年へ
        let [first, second] = r.half_years(y.settlement());
        assert_eq!((first.people, first.salary, first.payable()), (6, 1_200_000, 24_000));
        assert_eq!((second.excess, second.carry_over, second.payable()), (24_000, 3_800, 0));
        assert_eq!((second.bonus_people, second.bonus), (1, 100_000));
    }

    #[test]
    fn shortage_is_added_to_the_second_half() {
        let r = record(200_000);
        let y = r.compute().unwrap();
        // 2,400,000 → 1,600,000 − 1,040,000 = 560,000 → 28,000 → 28,588 → 28,500
        assert_eq!(y.settlement(), 28_500);
        let [first, second] = r.half_years(y.settlement());
        assert_eq!((first.payable(), second.shortage, second.payable()), (0, 28_500, 28_500));
    }

    #[test]
    fn insurance_deductions() {
        assert_eq!(life_insurance_deduction(20_000, 0, 0, 0, 0), 20_000);
        assert_eq!(life_insurance_deduction(20_001, 0, 0, 0, 0), 20_001); // 10,000.5 → 切上げ
        assert_eq!(life_insurance_deduction(90_000, 0, 0, 0, 0), 40_000);
        // 旧契約だけなら最高 5 万円。新旧両方は最高 4 万円だが、旧のほうが大きければ旧
        assert_eq!(life_insurance_deduction(0, 120_000, 0, 0, 0), 50_000);
        assert_eq!(life_insurance_deduction(30_000, 30_000, 0, 0, 0), 40_000);
        assert_eq!(life_insurance_deduction(30_000, 120_000, 0, 0, 0), 50_000);
        assert_eq!(life_insurance_deduction(0, 120_000, 100_000, 0, 120_000), 120_000);
        assert_eq!(earthquake_deduction(42_000, 14_800), 50_000); // 記入例
        assert_eq!(earthquake_deduction(0, 14_801), 12_401);
        assert_eq!(earthquake_deduction(10_000, 30_000), 25_000);
    }

    #[test]
    fn personal_deductions_respect_income_limits() {
        let mut r = record(100_000); // 1,200,000 → 460,000
        r.disability = Disability::General;
        r.single_status = SingleStatus::SingleParent;
        r.working_student = true;
        assert_eq!(r.compute().unwrap().personal, 270_000 + 350_000 + 270_000);
        r.other_income = 500_000; // 合計 960,000 > 890,000
        assert_eq!(r.compute().unwrap().personal, 270_000 + 350_000);
        r.other_income = 5_000_000;
        let y = r.compute().unwrap();
        assert_eq!(y.personal, 270_000);
        assert_eq!(y.basic, 670_000);
        assert_eq!(r.warnings().len(), 2);
    }

    #[test]
    fn unsupported_cases_are_errors() {
        assert!(WageRecord { year: 2027, ..record(80_000) }.compute().is_err());
        assert!(record(1_700_000).compute().is_err()); // 2,040 万円
    }

    #[test]
    fn warnings_point_out_missing_or_suspicious_input() {
        assert!(record(80_000).warnings().is_empty());
        let mut r = record(105_000);
        assert_eq!(r.warnings().len(), 12, "税額 0 円の月ごとに出す");
        r = record(80_000);
        r.salaries[11].pay_date = NaiveDate::from_ymd_opt(2027, 1, 10);
        r.birth_date = None;
        assert_eq!(r.warnings().len(), 2);
        assert!(!WageRecord::default().warnings().is_empty());
    }

    #[test]
    fn eras_and_minors() {
        let d = |y, m, d| NaiveDate::from_ymd_opt(y, m, d).unwrap();
        assert_eq!(era(d(1989, 1, 7)), ("昭和", 64));
        assert_eq!(era(d(1989, 1, 8)), ("平成", 1));
        assert_eq!(era(d(2019, 5, 1)), ("令和", 1));
        assert_eq!(reiwa(2026), 8);
        let mut r = record(80_000);
        assert!(!r.is_minor());
        r.birth_date = Some(d(2009, 1, 2));
        assert!(!r.is_minor());
        r.birth_date = Some(d(2009, 1, 3));
        assert!(r.is_minor());
        r.birth_date = None;
        assert!(!r.is_minor());
    }

    #[test]
    fn my_number_check_digit() {
        // 架空の番号（検査用数字の計算が合うだけのもの）
        assert_eq!(parse_my_number("1234 5678 9018").unwrap().as_deref(), Some("123456789018"));
        assert_eq!(parse_my_number("１２３４５６７８９０１８").unwrap().as_deref(), Some("123456789018"));
        assert_eq!(parse_my_number("  ").unwrap(), None);
        assert!(parse_my_number("123456789012").is_err());
        assert!(parse_my_number("12345").is_err());
    }
}
