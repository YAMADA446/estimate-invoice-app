//! 「専従者給与」タブ: 給与の入力、年末調整の結果、源泉徴収票などの PDF 出力。

use chrono::NaiveDate;
use eframe::egui::{self, Color32, RichText};

use super::{App, Nav, parse_date, text_field};
use crate::model::{comma, yen};
use crate::payroll::{
    Disability, HalfYear, MAX_BONUSES, MyNumbers, Payment, SingleStatus, WageRecord, YEAR, YearEnd, parse_my_number,
    reiwa,
};
use crate::payroll_pdf;

const WARN: Color32 = Color32::from_rgb(170, 95, 0);
const ERROR: Color32 = Color32::from_rgb(200, 40, 40);

/// 編集中の 1 人・1 年分。日付は入力途中の文字列で持ち、`current` で反映する。
pub(super) struct WageEditor {
    rec: WageRecord,
    /// 比較の基準（保存済みの内容、または新規作成した直後の内容）
    baseline: WageRecord,
    birth_text: String,
    hire_text: String,
    salary_dates: Vec<String>,
    bonus_dates: Vec<String>,
    fill_day: u32,
    fill_amount: i64,
    /// 保存済みの個人番号（比較の基準）
    saved_numbers: MyNumbers,
    payer_number: String,
    recipient_number: String,
    confirm_delete: bool,
}

fn date_text(d: Option<NaiveDate>) -> String {
    d.map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or_default()
}

fn optional_date(text: &str, label: &str) -> anyhow::Result<Option<NaiveDate>> {
    if text.trim().is_empty() {
        return Ok(None);
    }
    parse_date(text)
        .map(Some)
        .ok_or_else(|| anyhow::anyhow!("{label}は YYYY-MM-DD 形式で入力してください（{}）", text.trim()))
}

/// その月の day 日（月末を超えるときは月末）
fn day_in_month(year: i32, month: u32, day: u32) -> Option<NaiveDate> {
    (1..=day).rev().find_map(|d| NaiveDate::from_ymd_opt(year, month, d))
}

impl WageEditor {
    fn new(rec: WageRecord, numbers: MyNumbers) -> Self {
        Self {
            birth_text: date_text(rec.birth_date),
            hire_text: date_text(rec.hire_date),
            salary_dates: rec.salaries.iter().map(|p| date_text(p.pay_date)).collect(),
            bonus_dates: rec.bonuses.iter().map(|p| date_text(p.pay_date)).collect(),
            fill_day: 25,
            fill_amount: rec.salaries.iter().map(|p| p.amount).find(|&a| a > 0).unwrap_or(80_000),
            payer_number: numbers.payer.clone().unwrap_or_default(),
            recipient_number: numbers.recipient.clone().unwrap_or_default(),
            saved_numbers: numbers,
            confirm_delete: false,
            baseline: rec.clone(),
            rec,
        }
    }

    /// 入力中の日付を反映した内容。日付が不正なら Err。
    fn current(&self) -> anyhow::Result<WageRecord> {
        let mut r = self.rec.clone();
        r.birth_date = optional_date(&self.birth_text, "生年月日")?;
        r.hire_date = optional_date(&self.hire_text, "中途就職日")?;
        for (i, (p, t)) in r.salaries.iter_mut().zip(&self.salary_dates).enumerate() {
            p.pay_date = optional_date(t, &format!("{}月の支給日", i + 1))?;
        }
        for (i, (p, t)) in r.bonuses.iter_mut().zip(&self.bonus_dates).enumerate() {
            p.pay_date = optional_date(t, &format!("賞与{}の支給日", i + 1))?;
        }
        Ok(r)
    }

    /// 入力中の個人番号。正しくなければ Err。
    fn numbers(&self) -> anyhow::Result<MyNumbers> {
        Ok(MyNumbers {
            payer: parse_my_number(&self.payer_number).map_err(|e| e.context("支払者"))?,
            recipient: parse_my_number(&self.recipient_number).map_err(|e| e.context("受給者"))?,
        })
    }

    pub(super) fn dirty(&self) -> bool {
        self.current().map_or(true, |r| r != self.baseline) || self.numbers().map_or(true, |n| n != self.saved_numbers)
    }

    fn fill_months(&mut self) {
        for (i, (p, t)) in self.rec.salaries.iter_mut().zip(&mut self.salary_dates).enumerate() {
            p.amount = self.fill_amount;
            *t = date_text(day_in_month(self.rec.year, i as u32 + 1, self.fill_day));
        }
    }
}

#[derive(Clone, Copy)]
enum Action {
    Save,
    Slips,
    Ledger,
    Delete,
}

impl App {
    pub(super) fn reload_wages(&mut self) {
        let Some(db) = self.db.as_mut() else { return };
        match db.list_wage_records() {
            Ok(l) => self.wages = l,
            Err(e) => self.err(e),
        }
    }

    pub(super) fn open_wage(&mut self, id: i32) {
        let Some(db) = self.db.as_mut() else { return };
        match db.load_wage_record(id).and_then(|r| Ok((r, db.load_my_numbers(id)?))) {
            Ok((r, numbers)) => self.wage_editor = Some(WageEditor::new(r, numbers)),
            Err(e) => self.err(e),
        }
    }

    pub(super) fn new_wage(&mut self) {
        let Some(db) = self.db.as_mut() else { return };
        let payer = match db.load_payer_number() {
            Ok(n) => n,
            Err(e) => return self.err(e),
        };
        // 専従者は生計を一にする親族なので、住所は発行者と同じにしておく
        let address = format!("{}　{}", self.profile.address1, self.profile.address2).trim().to_string();
        let rec = WageRecord { address, ..WageRecord::default() };
        self.wage_editor = Some(WageEditor::new(rec, MyNumbers { payer, recipient: None }));
    }

    pub(super) fn save_wage(&mut self) -> bool {
        let (Some(db), Some(ed)) = (self.db.as_mut(), self.wage_editor.as_mut()) else { return false };
        let res = ed.current().and_then(|mut r| {
            anyhow::ensure!(!r.name.trim().is_empty(), "氏名を入力してください");
            let numbers = ed.numbers()?;
            db.save_wage_record(&mut r, &numbers)?;
            Ok((r, numbers))
        });
        match res {
            Ok((r, numbers)) => {
                ed.rec = r.clone();
                ed.baseline = r;
                ed.saved_numbers = numbers;
                let msg = format!("{}年分 {} を保存しました", ed.rec.year, ed.rec.name);
                self.ok(msg);
                self.reload_wages();
                true
            }
            Err(e) => {
                self.err(e);
                false
            }
        }
    }

    fn delete_wage(&mut self) {
        if let Some(id) = self.wage_editor.as_ref().and_then(|e| e.rec.id) {
            let Some(db) = self.db.as_mut() else { return };
            if let Err(e) = db.delete_wage_record(id) {
                return self.err(e);
            }
            self.ok("削除しました");
        }
        self.wage_editor = None;
        self.reload_wages();
    }

    fn export_wage(&mut self, slips: bool) {
        if !self.save_wage() || !self.ensure_fonts() {
            return;
        }
        let (Some(ed), Some(fonts)) = (self.wage_editor.as_ref(), self.pdf_fonts.as_ref()) else { return };
        let res = if slips {
            payroll_pdf::render_slips(&ed.rec, &self.profile, &ed.saved_numbers, fonts)
                .map(|b| (payroll_pdf::slip_file_name(&ed.rec), b))
        } else {
            payroll_pdf::render_ledger(&ed.rec, &self.profile, fonts)
                .map(|b| (payroll_pdf::ledger_file_name(&ed.rec), b))
        };
        match res {
            Ok((name, bytes)) => self.save_pdf(&name, &bytes),
            Err(e) => self.err(e),
        }
    }

    pub(super) fn ui_wage_list(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading("専従者給与");
            if ui.button("＋ 新規作成").clicked() {
                self.request_nav(Nav::NewWage);
            }
        });
        ui.separator();
        let selected = self.wage_editor.as_ref().and_then(|e| e.rec.id);
        let mut open: Option<i32> = None;
        egui::ScrollArea::vertical().show(ui, |ui| {
            for w in &self.wages {
                let tax = match w.compute() {
                    Ok(y) => format!("支払 {}  年税額 {}", yen(y.gross), yen(y.annual_tax)),
                    Err(_) => "年末調整の対象外".into(),
                };
                let text = format!("{}年（令和{}年）分\n{}\n{tax}", w.year, reiwa(w.year), w.name);
                if ui.selectable_label(selected == w.id, text).clicked() {
                    open = w.id;
                }
                ui.separator();
            }
            if self.wages.is_empty() {
                ui.label("まだありません。「＋ 新規作成」から作成してください。");
            }
        });
        if let Some(id) = open.filter(|&id| selected != Some(id)) {
            self.request_nav(Nav::OpenWage(id));
        }
    }

    pub(super) fn ui_wage_editor(&mut self, ui: &mut egui::Ui) {
        let Some(ed) = self.wage_editor.as_mut() else {
            ui.centered_and_justified(|ui| {
                ui.label(format!("左の一覧から選択するか、新規作成してください（{YEAR}年分に対応）"))
            });
            return;
        };
        let profile_incomplete = self.profile.name.is_empty() || self.profile.address1.is_empty();
        let mut action: Option<Action> = None;
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading(format!("{}年（令和{}年）分 専従者給与", ed.rec.year, reiwa(ed.rec.year)));
                if ed.rec.id.is_none() || ed.dirty() {
                    ui.colored_label(Color32::from_rgb(200, 120, 0), "● 未保存");
                }
            });
            ui.label(
                RichText::new(
                    "対象外: 受給者本人の配偶者控除・扶養控除、住宅ローン控除、前職の給与、年の途中の退職、ほかの勤務先が主の人（乙欄）。\
                     該当する場合はこの計算を使わないでください。",
                )
                .weak(),
            );
            ui.add_space(6.0);
            ui_recipient(ui, ed);
            ui.add_space(10.0);
            ui_payments(ui, ed);
            ui.add_space(10.0);
            ui_deductions(ui, &mut ed.rec);
            ui.add_space(10.0);
            ui.separator();

            match ed.current().and_then(|r| r.compute().map(|y| (r, y))) {
                Ok((rec, y)) => {
                    if profile_incomplete {
                        ui.colored_label(WARN, "⚠ 支払者の氏名・住所が空です。「発行者設定」で入力してください");
                    }
                    for w in rec.warnings() {
                        ui.colored_label(WARN, format!("⚠ {w}"));
                    }
                    ui_result(ui, &y);
                    ui.add_space(8.0);
                    ui_payment_slip(ui, &rec, &y);
                }
                Err(e) => {
                    ui.colored_label(ERROR, format!("{e:#}"));
                }
            }

            ui.add_space(10.0);
            ui.label(RichText::new("個人番号（マイナンバー）").strong());
            ui.label(
                RichText::new(
                    "給与支払報告書（市区町村提出用）にだけ印字します。「保存」でこの Mac のデータファイルに保存し、バックアップにも含まれます（暗号化はしません）。\
                     支払者の番号はすべての給与データで共通です。空欄なら欄を空けて出力します（手書き用）。",
                )
                .weak(),
            );
            ui.horizontal(|ui| {
                for (label, value) in [("支払者", &mut ed.payer_number), ("受給者", &mut ed.recipient_number)] {
                    ui.label(label);
                    ui.add(egui::TextEdit::singleline(value).password(true).hint_text("12 桁").desired_width(130.0));
                    if let Err(e) = parse_my_number(value) {
                        ui.colored_label(WARN, format!("{e}"));
                    }
                }
            });

            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.button(RichText::new("💾 保存").size(15.0)).clicked() {
                    action = Some(Action::Save);
                }
                if ui.button(RichText::new("📄 源泉徴収票・給与支払報告書").size(15.0)).clicked() {
                    action = Some(Action::Slips);
                }
                if ui.button(RichText::new("📄 源泉徴収簿").size(15.0)).clicked() {
                    action = Some(Action::Ledger);
                }
                ui.separator();
                if ed.confirm_delete {
                    ui.colored_label(ERROR, "本当に削除しますか？");
                    if ui.button("削除する").clicked() {
                        action = Some(Action::Delete);
                    }
                    if ui.button("キャンセル").clicked() {
                        ed.confirm_delete = false;
                    }
                } else if ui.button("削除").clicked() {
                    ed.confirm_delete = true;
                }
            });
            ui.add_space(8.0);
            ui_checklist(ui);
        });

        match action {
            Some(Action::Save) => {
                self.save_wage();
            }
            Some(Action::Slips) => self.export_wage(true),
            Some(Action::Ledger) => self.export_wage(false),
            Some(Action::Delete) => self.delete_wage(),
            None => {}
        }
    }
}

/// 円の入力欄
fn yen_input(ui: &mut egui::Ui, value: &mut i64) {
    ui.add(
        egui::DragValue::new(value)
            .speed(100.0)
            .range(0..=100_000_000)
            .prefix("¥ ")
            .custom_formatter(|v, _| comma(v as i64))
            .custom_parser(|s| s.replace([',', '¥', ' '], "").parse::<f64>().ok()),
    );
}

fn date_input(ui: &mut egui::Ui, id: impl std::hash::Hash + std::fmt::Debug, text: &mut String) {
    ui.push_id(id, |ui| {
        ui.add(text_field(text, 120.0).hint_text("YYYY-MM-DD"));
    });
}

fn ui_recipient(ui: &mut egui::Ui, ed: &mut WageEditor) {
    ui.label(RichText::new("受給者（専従者）").strong());
    egui::Grid::new("wage_recipient").num_columns(4).spacing([12.0, 6.0]).show(ui, |ui| {
        ui.label("氏名");
        ui.add(text_field(&mut ed.rec.name, 220.0).hint_text("見本　花子"));
        ui.label("フリガナ");
        ui.add(text_field(&mut ed.rec.kana, 220.0).hint_text("ミホン　ハナコ"));
        ui.end_row();
        ui.label("住所").on_hover_text("翌年 1 月 1 日現在の住所");
        ui.add(text_field(&mut ed.rec.address, 320.0));
        ui.label("職名");
        ui.add(text_field(&mut ed.rec.job_title, 220.0).hint_text("事務"));
        ui.end_row();
        ui.label("生年月日");
        date_input(ui, "birth", &mut ed.birth_text);
        ui.label("中途就職日").on_hover_text("年の途中から専従者になった場合だけ入力します");
        date_input(ui, "hire", &mut ed.hire_text);
        ui.end_row();
    });
}

fn ui_payments(ui: &mut egui::Ui, ed: &mut WageEditor) {
    ui.label(RichText::new("毎月の給料").strong());
    ui.horizontal(|ui| {
        ui.label("毎月");
        ui.add(egui::DragValue::new(&mut ed.fill_day).range(1..=31).suffix(" 日"));
        ui.label("に");
        yen_input(ui, &mut ed.fill_amount);
        if ui.button("12 か月分に入力").on_hover_text("支給日と支給額を上書きします").clicked() {
            ed.fill_months();
        }
    });
    egui::Grid::new("wage_salaries").num_columns(5).striped(true).spacing([14.0, 4.0]).show(ui, |ui| {
        for h in ["月", "支給日", "総支給額", "社会保険料（天引き）", "源泉徴収税額"] {
            ui.label(RichText::new(h).strong());
        }
        ui.end_row();
        for (i, (p, t)) in ed.rec.salaries.iter_mut().zip(&mut ed.salary_dates).enumerate() {
            ui.label(format!("{}月", i + 1));
            payment_row(ui, ("salary", i), p, t);
            ui.end_row();
        }
    });

    ui.add_space(6.0);
    ui.label(RichText::new("賞与").strong());
    let mut remove = None;
    egui::Grid::new("wage_bonuses").num_columns(6).spacing([14.0, 4.0]).show(ui, |ui| {
        for (i, (p, t)) in ed.rec.bonuses.iter_mut().zip(&mut ed.bonus_dates).enumerate() {
            ui.label(format!("賞与{}", i + 1));
            payment_row(ui, ("bonus", i), p, t);
            if ui.button("✕").on_hover_text("行を削除").clicked() {
                remove = Some(i);
            }
            ui.end_row();
        }
    });
    if let Some(i) = remove {
        ed.rec.bonuses.remove(i);
        ed.bonus_dates.remove(i);
    }
    if ed.rec.bonuses.len() < MAX_BONUSES && ui.button("＋ 賞与を追加").clicked() {
        ed.rec.bonuses.push(Payment::default());
        ed.bonus_dates.push(String::new());
    }
}

fn payment_row(ui: &mut egui::Ui, id: (&str, usize), p: &mut Payment, date: &mut String) {
    date_input(ui, id, date);
    yen_input(ui, &mut p.amount);
    yen_input(ui, &mut p.social_insurance);
    yen_input(ui, &mut p.tax);
}

fn ui_deductions(ui: &mut egui::Ui, r: &mut WageRecord) {
    ui.label(RichText::new("控除の申告（その年に受給者本人が支払った金額）").strong());
    egui::Grid::new("wage_deductions").num_columns(4).spacing([12.0, 6.0]).show(ui, |ui| {
        let rows: [[(&str, &mut i64); 2]; 5] = [
            [
                ("社会保険料（国保・国民年金など）", &mut r.declared_social_insurance),
                ("　うち国民年金・国民年金基金", &mut r.national_pension),
            ],
            [("小規模企業共済・iDeCo", &mut r.mutual_aid), ("給与以外の所得の見積額", &mut r.other_income)],
            [("生命保険料（新）", &mut r.life_new), ("生命保険料（旧）", &mut r.life_old)],
            [("個人年金保険料（新）", &mut r.pension_new), ("個人年金保険料（旧）", &mut r.pension_old)],
            [("地震保険料", &mut r.earthquake), ("旧長期損害保険料", &mut r.old_long_term)],
        ];
        for row in rows {
            for (label, value) in row {
                ui.label(label);
                yen_input(ui, value);
            }
            ui.end_row();
        }
        ui.label("介護医療保険料");
        yen_input(ui, &mut r.medical_care);
        ui.label("障害者");
        egui::ComboBox::from_id_salt("disability").selected_text(r.disability.label()).show_ui(ui, |ui| {
            for v in Disability::ALL {
                ui.selectable_value(&mut r.disability, v, v.label());
            }
        });
        ui.end_row();
        ui.label("寡婦・ひとり親");
        egui::ComboBox::from_id_salt("single_status").selected_text(r.single_status.label()).show_ui(ui, |ui| {
            for v in SingleStatus::ALL {
                ui.selectable_value(&mut r.single_status, v, v.label());
            }
        });
        ui.label("勤労学生");
        ui.checkbox(&mut r.working_student, "該当する");
        ui.end_row();
    });
    ui.label("摘要（源泉徴収票に印字。4 行まで）");
    ui.add(egui::TextEdit::multiline(&mut r.remarks).desired_rows(2).desired_width(f32::INFINITY));
}

fn ui_result(ui: &mut egui::Ui, y: &YearEnd) {
    ui.label(RichText::new("年末調整の結果").strong());
    egui::Grid::new("wage_result").num_columns(2).spacing([24.0, 2.0]).show(ui, |ui| {
        for (label, n) in [
            ("支払金額", y.gross),
            ("給与所得控除後の金額（調整控除後）", y.adjusted_income),
            ("所得控除の額の合計額", y.deductions),
            ("　うち基礎控除", y.basic),
            ("課税給与所得金額", y.taxable),
            ("毎月の源泉徴収税額の合計", y.withheld),
        ] {
            ui.label(label);
            ui.label(yen(n));
            ui.end_row();
        }
        ui.label(RichText::new("年税額（源泉徴収票の源泉徴収税額）").strong());
        ui.label(RichText::new(yen(y.annual_tax)).strong().size(18.0));
        ui.end_row();
        let s = y.settlement();
        ui.label("過不足");
        ui.label(match s {
            0 => "なし".to_string(),
            1.. => format!("{} 不足（受給者から徴収）", yen(s)),
            _ => format!("{} 超過（受給者へ還付）", yen(-s)),
        });
        ui.end_row();
    });
}

/// 納付書への転記用
fn ui_payment_slip(ui: &mut egui::Ui, rec: &WageRecord, y: &YearEnd) {
    let halves = rec.half_years(y.settlement());
    ui.label(RichText::new("納付書に書く金額（納期の特例・半年分、この受給者の分）").strong());
    egui::Grid::new("wage_slip").num_columns(3).striped(true).spacing([24.0, 2.0]).show(ui, |ui| {
        for h in ["", "1〜6月", "7〜12月"] {
            ui.label(RichText::new(h).strong());
        }
        ui.end_row();
        type Cell = fn(&HalfYear) -> String;
        let rows: [(&str, Cell); 8] = [
            ("俸給・給料等 人員（各月の人数の合計）", |h| format!("{} 人", h.people)),
            ("俸給・給料等 支給額 / 税額", |h| format!("{} / {}", yen(h.salary), yen(h.salary_tax))),
            ("賞与 人員", |h| format!("{} 人", h.bonus_people)),
            ("賞与 支給額 / 税額", |h| format!("{} / {}", yen(h.bonus), yen(h.bonus_tax))),
            ("年末調整による不足税額", |h| yen(h.shortage)),
            ("年末調整による超過税額", |h| yen(h.excess)),
            ("本税（納付額）", |h| yen(h.payable())),
            ("翌年に繰り越す超過額", |h| yen(h.carry_over)),
        ];
        for (label, cell) in rows {
            ui.label(label);
            for h in &halves {
                ui.label(cell(h));
            }
            ui.end_row();
        }
    });
}

fn ui_checklist(ui: &mut egui::Ui) {
    egui::CollapsingHeader::new(format!("提出先と期限（令和{}年分）", reiwa(YEAR))).default_open(true).show(ui, |ui| {
        for t in [
            "税務署: 納付書（所得税徴収高計算書）。納期の特例なら 7〜12 月分は 2027年1月20日まで。納付額が 0 円でも提出します",
            "市区町村: 給与支払報告書（出力した PDF の左半分）に、市区町村の総括表を添えて 2027年2月1日まで",
            "受給者: 源泉徴収票（右半分）を 2027年2月1日までに渡す",
            "税務署用の源泉徴収票は不要です（令和8年分から、給与支払報告書を出せば提出したとみなされます）",
            "源泉徴収簿は提出せず、手元で保管します",
        ] {
            ui.label(format!("・{t}"));
        }
        ui.hyperlink_to(
            "国税庁: 法定調書の作成と提出の手引（令和8年分）",
            "https://www.nta.go.jp/publication/pamph/hotei/tebiki2026/index.htm",
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Tab;
    use crate::db::Db;

    #[test]
    fn fill_months_clamps_to_the_end_of_month() {
        let mut ed = WageEditor::new(WageRecord::default(), MyNumbers::default());
        assert!(!ed.dirty());
        ed.fill_day = 31;
        ed.fill_months();
        assert!(ed.dirty());
        let r = ed.current().unwrap();
        assert_eq!(r.salaries[1].pay_date, NaiveDate::from_ymd_opt(2026, 2, 28));
        assert_eq!(r.salaries[11].pay_date, NaiveDate::from_ymd_opt(2026, 12, 31));
        assert_eq!(r.compute().unwrap().gross, 960_000);
    }

    #[test]
    fn text_fields_keep_their_width_in_a_grid() {
        let ctx = egui::Context::default();
        let mut width = 0.0;
        let mut text = String::new();
        for _ in 0..3 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                egui::Grid::new("g").num_columns(4).show(ui, |ui| {
                    ui.label("氏名");
                    width = ui.add(text_field(&mut text, 220.0)).rect.width();
                    ui.label("フリガナ");
                    ui.end_row();
                });
            });
            out.textures_delta.clear();
        }
        assert!(width >= 220.0, "{width}");
    }

    #[test]
    fn invalid_dates_count_as_unsaved_changes() {
        let mut ed = WageEditor::new(WageRecord::default(), MyNumbers::default());
        ed.birth_text = "1980-13-01".into();
        assert!(ed.current().is_err());
        assert!(ed.dirty());
        ed.birth_text = "1980/4/1".into();
        assert_eq!(ed.current().unwrap().birth_date, NaiveDate::from_ymd_opt(1980, 4, 1));
    }

    #[test]
    fn tab_draws_and_saves_without_a_window() {
        let ctx = egui::Context::default();
        let mut app = App::empty(ctx.clone());
        app.db = Some(Db::open_in_memory().unwrap());
        app.tab = Tab::Wages;
        app.new_wage();
        let draw = |app: &mut App| {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                app.ui_wage_list(ui);
                app.ui_wage_editor(ui);
            });
            out.textures_delta.clear(); // 画面がないので描画データは捨てる
        };
        draw(&mut app);
        assert!(!app.save_wage(), "氏名が空なら保存しない");

        let ed = app.wage_editor.as_mut().unwrap();
        ed.rec.name = "見本　花子".into();
        ed.rec.bonuses.push(Payment::default());
        ed.bonus_dates.push("2026-12-10".into());
        ed.fill_months();
        assert!(app.has_unsaved());
        assert!(app.save_wage());
        assert!(!app.has_unsaved());
        draw(&mut app);

        let id = app.wages[0].id.unwrap();
        app.open_wage(id);
        assert!(!app.has_unsaved(), "開き直した直後は未保存にならない");
        // 未保存のまま別のタブへ移ろうとすると確認待ちになる
        app.wage_editor.as_mut().unwrap().fill_amount = 90_000;
        app.wage_editor.as_mut().unwrap().fill_months();
        app.request_nav(Nav::Tab(Tab::Invoices));
        assert!(app.pending_nav.is_some() && app.tab == Tab::Wages);
        app.pending_nav = None;

        // 個人番号は「保存」で残り、開き直すと入力済みになる。誤った番号は保存しない
        app.open_wage(id);
        let ed = app.wage_editor.as_mut().unwrap();
        ed.payer_number = "1234 5678 9018".into();
        ed.recipient_number = "123456789012".into();
        assert!(app.has_unsaved());
        assert!(!app.save_wage());
        app.wage_editor.as_mut().unwrap().recipient_number = "123456789018".into();
        assert!(app.save_wage());
        assert!(!app.has_unsaved());
        app.open_wage(id);
        let ed = app.wage_editor.as_ref().unwrap();
        assert_eq!((ed.payer_number.as_str(), ed.recipient_number.as_str()), ("123456789018", "123456789018"));
        draw(&mut app);

        // 新しい給与データには支払者の番号だけを引き継ぐ
        app.new_wage();
        let ed = app.wage_editor.as_ref().unwrap();
        assert_eq!((ed.payer_number.as_str(), ed.recipient_number.as_str()), ("123456789018", ""));
        app.open_wage(id);

        app.delete_wage();
        assert!(app.wages.is_empty() && app.wage_editor.is_none());
    }
}
