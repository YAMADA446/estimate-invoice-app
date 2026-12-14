//! 専従者給与の PDF 出力（A4 横、座標は pt・左上原点）。
//!
//! - 給与支払報告書（個人別明細書）と給与所得の源泉徴収票（受給者交付用）を左右に並べた 1 枚。
//!   欄の配置は国税庁が公開している令和8年分の様式に合わせている。
//!   <https://www.nta.go.jp/taxes/tetsuzuki/shinsei/annai/hotei/23100051.htm>
//! - 源泉徴収簿（手元に保管する帳簿）。年末調整欄の丸数字は国税庁の様式と同じ。

use anyhow::Result;
use chrono::{Datelike, NaiveDate};

use crate::model::{Profile, comma};
use crate::payroll::{Disability, Payment, SingleStatus, WageRecord, YearEnd, era, reiwa};
use crate::pdf::{Align, BLACK, Canvas, Fonts, GRAY_FILL, PAGE_H, PAGE_W, render_page};

const THIN: (u8, u8, u8) = (0xa0, 0xa0, 0xa0);

/// 個人番号。保存せず、出力のたびに受け取る。None の欄は空けておく（手書き用）。
#[derive(Clone, Default)]
pub struct MyNumbers {
    pub payer: Option<String>,
    pub recipient: Option<String>,
}

pub fn slip_file_name(w: &WageRecord) -> String {
    format!("給与支払報告書_源泉徴収票_{}_{}.pdf", w.year, compact(&w.name))
}

pub fn ledger_file_name(w: &WageRecord) -> String {
    format!("源泉徴収簿_{}_{}.pdf", w.year, compact(&w.name))
}

fn compact(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace() && !matches!(c, '/' | ':')).collect()
}

/// 給与支払報告書（左・市区町村提出用）と源泉徴収票（右・受給者交付用）
pub fn render_slips(w: &WageRecord, payer: &Profile, numbers: &MyNumbers, fonts: &Fonts) -> Result<Vec<u8>> {
    let y = w.compute()?;
    render_page(PAGE_H, PAGE_W, fonts, |c| {
        for (ox, side) in [(0.0, Side::Report), (410.0, Side::Slip)] {
            let mut f = Form { c, ox };
            draw_form(&mut f, side);
            draw_values(&mut f, side, w, &y, payer, numbers);
        }
        c.line(423.2, 8.0, 423.2, 588.0, 0.5, true, BLACK);
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    /// 給与支払報告書（個人別明細書）
    Report,
    /// 給与所得の源泉徴収票（受給者交付用）。個人番号の欄は斜線
    Slip,
}

/// 左右の票で共通の座標（左の票を基準）を使うための入れ物
struct Form<'f, 'a, 'b> {
    c: &'f mut Canvas<'a, 'b>,
    ox: f32,
}

impl Form<'_, '_, '_> {
    fn h(&mut self, y: f32, x0: f32, x1: f32) {
        self.c.line(self.ox + x0, y, self.ox + x1, y, 0.6, false, BLACK);
    }

    fn v(&mut self, x: f32, y0: f32, y1: f32) {
        self.c.line(self.ox + x, y0, self.ox + x, y1, 0.6, false, BLACK);
    }

    fn thin(&mut self, x: f32, y0: f32, y1: f32) {
        self.c.line(self.ox + x, y0, self.ox + x, y1, 0.3, false, THIN);
    }

    fn dotted_h(&mut self, y: f32, x0: f32, x1: f32) {
        self.c.line(self.ox + x0, y, self.ox + x1, y, 0.5, true, BLACK);
    }

    /// 使わない欄の斜線（左下から右上）
    fn slash(&mut self, x0: f32, y0: f32, x1: f32, y1: f32) {
        self.c.line(self.ox + x0, y1, self.ox + x1, y0, 0.8, false, BLACK);
    }

    /// (cx, cy) を中心に、改行区切りの文字を中央揃えで書く
    fn label(&mut self, cx: f32, cy: f32, text: &str, size: f32) {
        let lines: Vec<&str> = text.split('\n').collect();
        let step = size * 1.2;
        let top = cy - (step * (lines.len() as f32 - 1.0) + size) / 2.0;
        for (i, l) in lines.iter().enumerate() {
            self.c.text_at(self.ox + cx, top + step * i as f32, l, size, false, Align::Center, BLACK);
        }
    }

    /// 縦書き（y0〜y1 に均等に割り付ける）。括弧は縦書き用の字形に置き換える
    fn vertical(&mut self, cx: f32, y0: f32, y1: f32, text: &str, size: f32) {
        let n = text.chars().count() as f32;
        let step = (y1 - y0) / n;
        for (i, ch) in text.chars().enumerate() {
            let ch = match ch {
                '（' => '︵',
                '）' => '︶',
                _ => ch,
            };
            let y = y0 + step * (i as f32 + 0.5) - size / 2.0;
            self.c.text_at(self.ox + cx, y, &ch.to_string(), size, false, Align::Center, BLACK);
        }
    }

    fn small(&mut self, x: f32, y: f32, text: &str, align: Align) {
        self.c.text_at(self.ox + x, y, text, 5.0, false, align, BLACK);
    }

    /// 幅 w に収まるように縮めて左寄せ
    fn fit(&mut self, x: f32, cy: f32, w: f32, text: &str, size: f32) {
        let width = self.c.f.regular.width(text, size);
        let size = if width > w { size * w / width } else { size };
        self.c.text_at(self.ox + x, cy - size / 2.0, text, size, false, Align::Left, BLACK);
    }

    /// 金額（x は右端、cy は縦の中心）
    fn money(&mut self, x: f32, cy: f32, n: i64, size: f32) {
        self.c.text_at(self.ox + x - 4.0, cy - size / 2.0, &comma(n), size, false, Align::Right, BLACK);
    }

    /// 該当する欄の丸
    fn mark(&mut self, cx: f32, cy: f32) {
        self.c.circle(self.ox + cx, cy, 4.2, 0.9, BLACK);
    }

    /// 1 桁ずつのマス目（4 桁ごとの線は濃くする）。桁は右詰め
    fn digit_cells(&mut self, x0: f32, x1: f32, y0: f32, y1: f32, cells: usize, value: Option<&str>) {
        let step = (x1 - x0) / cells as f32;
        for i in 1..cells {
            let x = x0 + step * i as f32;
            if (cells - i).is_multiple_of(4) { self.v(x, y0, y1) } else { self.thin(x, y0, y1) }
        }
        if let Some(v) = value {
            let skip = cells - v.chars().count().min(cells);
            for (i, ch) in v.chars().enumerate() {
                let cx = x0 + step * ((skip + i) as f32 + 0.5);
                self.label(cx, (y0 + y1) / 2.0, &ch.to_string(), 9.0);
            }
        }
    }
}

// 票の左右の端と、よく使う縦線
const X0: f32 = 24.2;
const X1: f32 = 421.1;

/// 枠と見出し
fn draw_form(f: &mut Form, side: Side) {
    let report = side == Side::Report;
    let top = if report { 8.1 } else { 25.5 };

    // 横線（全幅）と外枠
    for y in [25.5, 89.4, 103.4, 124.1, 150.1, 177.5, 188.4, 210.4, 260.0, 277.8, 311.9, 346.1, 478.0, 530.4, 588.8] {
        f.h(y, X0, X1);
    }
    f.v(X0, top, 588.8);
    f.v(X1, top, 588.8);

    if report {
        f.h(8.1, X0, X1);
        f.h(14.8, X0, X1);
        for x in [219.5, 281.5, 351.5] {
            f.v(x, 8.1, 25.5);
        }
        for i in 1..18 {
            f.v(X0 + 10.85 * i as f32, 14.8, 25.5);
        }
        for (x, t) in [(26.0, "※"), (221.0, "※種　　別"), (283.0, "※整 理 番 号"), (353.0, "※")] {
            f.small(x, 9.0, t, Align::Left);
        }
        f.vertical(14.5, 26.0, 166.0, "給与支払報告書（個人別明細書）", 9.0);
        f.c.circle(14.8, 16.0, 7.2, 0.7, BLACK);
    } else {
        f.vertical(19.0, 528.0, 588.0, "（受給者交付用）", 6.5);
    }

    // 支払を受ける者
    for x in [50.0, 64.9, 253.6] {
        f.v(x, 25.5, 89.4);
    }
    f.v(267.5, 65.1, 89.4);
    f.h(34.8, 253.6, X1);
    f.h(50.1, 253.6, X1);
    f.h(65.1, 253.6, X1);
    f.h(75.0, 267.5, X1);
    f.label(37.0, 57.5, "支　払\n\nを受け\n\nる　者", 5.8);
    f.vertical(57.4, 36.0, 79.0, if report { "住所" } else { "住所又は居所" }, 6.0);
    f.small(255.0, 27.2, "（受給者番号）", Align::Left);
    f.small(255.0, 51.6, "（役職名）", Align::Left);
    f.small(269.0, 66.6, "（フリガナ）", Align::Left);
    f.label(260.5, 71.0, "氏", 6.5);
    f.label(260.5, 83.0, "名", 6.5);
    if report {
        f.h(34.8, 64.9, 253.6);
        f.small(66.0, 27.2, "※区分", Align::Left);
        f.small(255.0, 36.4, "（個人番号）", Align::Left);
        f.v(295.4, 34.8, 50.1);
    } else {
        f.slash(253.6, 34.8, X1, 50.1);
    }

    // 支払金額など
    for x in [107.0, 187.0, 267.5, 344.4] {
        f.v(x, 89.4, 124.1);
    }
    f.label(65.6, 96.4, "種　　　　　　別", 6.5);
    f.label(147.0, 96.4, "支　払　金　額", 6.5);
    f.label(227.2, 96.6, "給与所得控除後の金額\n（ 調 整 控 除 後 ）", 5.4);
    f.label(306.0, 96.4, "所得控除の額の合計額", 6.3);
    f.label(382.7, 96.4, "源 泉 徴 収 税 額", 6.5);
    for x in [187.0, 267.5, 344.4, X1] {
        f.small(x - 1.5, 105.0, "円", Align::Right);
    }
    for x in [108.5, 346.0] {
        f.small(x, 105.0, "内", Align::Left);
    }

    // 配偶者・扶養親族の数
    f.v(43.0, 150.1, 177.5);
    f.v(61.1, 137.1, 177.5);
    for x in [79.5, 141.8, 312.8, 337.1, 396.8] {
        f.v(x, 124.1, 177.5);
    }
    for x in [180.1, 235.8, 274.5, 375.9] {
        f.v(x, 141.5, 177.5);
    }
    for x in [162.6, 218.4, 257.1, 295.4] {
        f.v(x, 150.1, 177.5);
    }
    f.h(137.1, 61.1, 79.5);
    f.h(141.5, 141.8, 312.8);
    f.h(141.5, 337.1, 396.8);
    f.h(157.6, X0, 61.1);
    for x in [197.2, 355.0] {
        f.c.line(f.ox + x, 151.0, f.ox + x, 177.5, 0.5, true, BLACK);
    }
    f.label(51.8, 131.0, "（源泉）控除対象配偶者", 4.9);
    f.label(42.6, 143.0, "の 有 無 等", 5.4);
    f.label(70.3, 143.8, "老人", 5.4);
    f.label(33.6, 154.2, "有", 5.0);
    f.label(52.0, 154.2, "従有", 5.0);
    f.label(110.6, 137.2, "配 偶 者（特 別）\n控　除　の　額", 6.0);
    f.label(227.3, 133.0, "控 除 対 象 扶 養 親 族 等 の 数\n（ 配 偶 者 を 除 く 。）", 5.8);
    for (x, t) in [(161.0, "特　定"), (208.0, "老　　人"), (255.2, "その他"), (293.7, "特　親")] {
        f.label(x, 146.0, t, 5.6);
    }
    f.label(325.0, 137.2, "16歳未満\n扶養親族\nの数", 5.0);
    f.label(367.0, 133.0, "障 害 者 の 数\n（本人を除く。）", 5.4);
    f.label(356.5, 146.0, "特　別", 5.6);
    f.label(386.4, 146.0, "その他", 5.2);
    f.label(409.0, 137.2, "非居住者\nである\n親族の数", 5.0);
    f.small(140.3, 151.8, "円", Align::Right);
    for x in [162.6, 218.4, 257.1, 295.4, 337.1, 375.9, 396.8, X1] {
        f.small(x - 1.2, 151.8, "人", Align::Right);
    }
    for x in [180.1, 235.8, 274.5, 312.8] {
        f.small(x - 1.2, 151.8, "従人", Align::Right);
    }
    for x in [196.4, 354.2] {
        f.small(x, 151.8, "内", Align::Right);
    }

    // 社会保険料等
    for x in [103.5, 190.5, 267.5, 344.4] {
        f.v(x, 177.5, 210.4);
    }
    for (x, t) in [
        (63.8, "特定親族特別控除の額"),
        (147.0, "社会保険料等の金額"),
        (229.0, "生命保険料の控除額"),
        (306.0, "地震保険料の控除額"),
        (382.7, "住宅借入金等特別控除の額"),
    ] {
        f.label(x, 183.0, t, 5.8);
    }
    for x in [103.5, 190.5, 267.5, 344.4, X1] {
        f.small(x - 1.5, 190.0, "円", Align::Right);
    }
    f.small(105.0, 190.0, "内", Align::Left);
    f.small(25.5, 212.0, "（摘要）", Align::Left);

    // 生命保険料・住宅借入金等の内訳
    for x in [53.8, 89.6, 127.9, 162.6, 235.8, 274.5, 309.2, 348.1] {
        f.v(x, 260.0, 311.9);
    }
    f.v(200.9, 260.0, 277.8);
    f.v(382.9, 260.0, 277.8);
    f.h(294.9, 53.8, X1);
    for x in [194.0, 215.0] {
        f.thin(x, 277.8, 311.9);
    }
    f.label(39.0, 269.0, "生命保険料の\n金額の内訳", 4.5);
    f.label(39.0, 294.9, "住宅借入金等\n特別控除の額\nの内訳", 4.5);
    for (x, t) in [
        (71.7, "新生命保険料\nの金額"),
        (145.2, "旧生命保険料\nの金額"),
        (218.3, "介護医療保\n険料の金額"),
        (291.8, "新個人年金\n保険料の金額"),
        (365.5, "旧個人年金\n保険料の金額"),
    ] {
        f.label(x, 269.0, t, 4.9);
    }
    for x in [127.9, 200.9, 274.5, 348.1, X1] {
        f.small(x - 1.5, 261.5, "円", Align::Right);
    }
    for (y, n) in [(286.4, "1"), (303.4, "2")] {
        let left = if n == "1" {
            "住宅借入金等\n特別控除適用数"
        } else {
            "住宅借入金等\n特別控除可能額"
        };
        f.label(71.7, y, left, 4.4);
        f.label(145.2, y, &format!("居住開始年月日\n（{n}回目）"), 4.4);
        f.label(255.2, y, &format!("住宅借入金等特別\n控除区分（{n}回目）"), 4.2);
        f.label(328.6, y, &format!("住宅借入金等\n年末残高（{n}回目）"), 4.2);
        for (x, t) in [(193.0, "年"), (214.0, "月"), (234.6, "日"), (419.6, "円")] {
            f.small(x, y - 7.2, t, Align::Right);
        }
    }
    f.small(126.4, 296.2, "円", Align::Right);

    // 控除対象配偶者と、その右の金額欄
    for x in [235.8, 274.5, 309.2, 348.1, 382.9] {
        f.v(x, 311.9, 346.1);
    }
    f.h(330.1, 274.5, X1);
    f.label(37.0, 329.0, "（源泉・特別）\n控除対象\n配偶者", 4.4);
    f.label(218.3, 329.0, "配偶者の\n合計所得", 5.0);
    f.label(291.8, 321.0, "国民年金保険\n料等の金額", 4.9);
    f.label(365.5, 321.0, "旧長期損害\n保険料の金額", 4.9);
    f.label(291.8, 338.2, "基礎控除の額", 4.9);
    f.label(365.5, 338.2, "所得金額\n調整控除額", 4.9);
    for (x, y) in [(274.5, 313.3), (348.1, 313.3), (X1, 313.3), (348.1, 331.5), (X1, 331.5)] {
        f.small(x - 1.5, y, "円", Align::Right);
    }
    draw_person(f, report, 50.0, 76.0, 169.6, 180.1, 200.9, 311.9, 34.2);

    // 控除対象扶養親族等・16歳未満の扶養親族（専従者給与では使わないので常に空欄）
    for x in [43.0, 214.9, 221.9, 372.4] {
        f.v(x, 346.1, 478.0);
    }
    f.vertical(33.6, 378.0, 446.0, "控除対象扶養親族等", 6.0);
    f.vertical(208.0, 374.0, 450.0, "16歳未満の扶養親族", 5.6);
    for i in 0..4 {
        let y = 346.1 + 33.0 * i as f32;
        f.label(46.5, y + 16.5, &(i + 1).to_string(), 5.0);
        f.label(218.4, y + 16.5, &(i + 1).to_string(), 5.0);
        draw_person(f, report, 50.0, 76.0, 169.6, 180.1, 200.9, y, 33.0);
        draw_person(f, report, 221.9, 246.6, 340.6, 351.5, 372.4, y, 33.0);
        if i > 0 {
            f.h(y, 43.0, 200.9);
            f.h(y, 214.9, 372.4);
        }
    }
    if report {
        f.h(360.0, 372.4, X1);
        f.h(420.9, 372.4, X1);
        f.h(432.1, 372.4, X1);
        f.label(396.7, 353.0, "5人目以降の控除対象扶養\n親族等の個人番号", 3.8);
        f.label(396.7, 426.5, "5人目以降の16歳未満の\n扶養親族の個人番号", 3.8);
    } else {
        f.slash(372.4, 346.1, X1, 478.0);
    }

    // 本人の区分・中途就退職・生年月日
    for x in [46.5, 64.9, 83.0, 100.0, 117.4, 152.2, 169.6, 187.0, 204.4, 221.9, 309.2] {
        f.v(x, 478.0, 530.4);
    }
    f.v(134.9, 487.8, 530.4);
    for x in [239.2, 257.1, 274.5, 291.9, 368.9, 386.4, 403.8] {
        f.v(x, 494.2, 530.4);
    }
    f.h(487.8, 117.4, 152.2);
    f.h(494.2, 221.9, X1);
    f.h(513.8, X0, 204.4);
    f.h(513.8, 221.9, X1);
    f.slash(204.4, 478.0, 221.9, 530.4);
    for (x, t) in [
        (35.3, "未成年者"),
        (55.7, "外国人"),
        (74.0, "死亡退職"),
        (91.5, "災害者"),
        (108.7, "乙欄"),
        (160.9, "寡婦"),
        (178.3, "ひとり親"),
        (195.7, "勤労学生"),
    ] {
        f.vertical(x, 479.5, 512.5, t, 5.4);
    }
    f.label(134.8, 483.0, "本人が障害者", 4.8);
    f.vertical(126.1, 489.0, 512.5, "特別", 5.4);
    f.vertical(143.5, 489.0, 512.5, "その他", 5.4);
    f.label(265.5, 486.2, "中 途 就 ・ 退 職", 5.8);
    f.label(365.2, 486.2, "受 給 者 生 年 月 日", 5.8);
    for (x, t) in [
        (230.5, "就職"),
        (248.1, "退職"),
        (265.8, "年"),
        (283.2, "月"),
        (300.5, "日"),
        (339.0, "元号"),
        (377.6, "年"),
        (395.1, "月"),
        (412.4, "日"),
    ] {
        f.label(x, 504.0, t, 5.6);
    }

    // 支払者
    f.v(46.5, 530.4, 588.8);
    f.v(89.6, if report { 530.4 } else { 547.9 }, 588.8);
    f.h(547.9, 46.5, X1);
    f.h(573.9, 46.5, X1);
    f.vertical(35.3, 534.0, 585.0, "支払者", 6.0);
    f.label(68.0, 560.9, "住所（居所）\n又は所在地", 5.4);
    f.label(68.0, 581.4, "氏名又は名称", 5.4);
    f.label(300.0, 584.0, "（電話）", 5.0);
    if report {
        f.label(68.0, 539.2, "個人番号又は\n法人番号", 5.4);
        f.v(225.2, 530.4, 547.9);
        f.small(229.0, 536.6, "（右詰で記載してください。）", Align::Left);
    } else {
        f.slash(46.5, 530.4, X1, 547.9);
    }
}

/// 配偶者・扶養親族 1 人分の欄（フリガナ・氏名・区分・個人番号）
#[allow(clippy::too_many_arguments)]
fn draw_person(f: &mut Form, report: bool, x0: f32, name: f32, kubun: f32, value: f32, x1: f32, y: f32, h: f32) {
    let number_y = y + h - 13.0;
    f.v(x0, y, y + h);
    f.v(x1, y, y + h);
    f.h(number_y, x0, x1);
    for x in [name, kubun, value] {
        f.v(x, y, number_y);
    }
    f.dotted_h(y + 8.8, x0, kubun);
    let cx = (x0 + name) / 2.0;
    f.label(cx, y + 4.5, "（フリガナ）", 4.4);
    f.label(cx, y + 14.6, "氏名", 5.2);
    f.label((kubun + value) / 2.0, y + 10.2, "区\n分", 5.0);
    if report {
        f.label(cx, number_y + 6.5, "個人番号", 5.0);
        f.v(name, number_y, y + h);
        f.digit_cells(name, x1, number_y, y + h, 12, None);
    } else {
        f.slash(x0, number_y, x1, y + h);
    }
}

/// 記載内容
fn draw_values(f: &mut Form, side: Side, w: &WageRecord, y: &YearEnd, payer: &Profile, numbers: &MyNumbers) {
    let report = side == Side::Report;
    if !report {
        f.c.text_at(f.ox + 85.0, 6.5, &format!("令和　{}　年分", reiwa(w.year)), 11.0, false, Align::Left, BLACK);
        f.c.text_at(f.ox + 182.0, 5.5, "給与所得の源泉徴収票", 13.0, true, Align::Left, BLACK);
    } else {
        // 左上の丸は住民税の年度（令和8年分の給与なら 9）
        f.label(14.8, 16.0, &reiwa(w.year + 1).to_string(), 9.0);
    }

    // 支払を受ける者
    let size = 9.0;
    let lines = wrap(f.c.f, &w.address, size, 180.0);
    let top = if report { 62.0 } else { 57.5 } - lines.len() as f32 * 6.5;
    for (i, l) in lines.iter().enumerate() {
        f.c.text_at(f.ox + 69.0, top + 13.0 * i as f32, l, size, false, Align::Left, BLACK);
    }
    if report {
        f.digit_cells(295.4, X1, 34.8, 50.1, 12, numbers.recipient.as_deref());
    }
    f.fit(300.0, 57.8, 118.0, &w.job_title, 8.0);
    f.fit(300.0, 70.2, 118.0, &w.kana, 7.5);
    f.fit(300.0, 82.3, 118.0, &w.name, 10.5);

    // 金額
    let kinds = if y.bonus.amount > 0 { "給料・賞与" } else { "給料" };
    f.label(65.6, 114.5, kinds, 8.5);
    for (x, n) in [(187.0, y.gross), (267.5, y.adjusted_income), (344.4, y.deductions), (X1, y.annual_tax)] {
        f.money(x, 117.0, n, 9.5);
    }
    if y.mutual_aid > 0 {
        f.money(190.5 - 8.0, 193.4, y.mutual_aid, 6.0);
    }
    for (x, n) in [(190.5, y.social_total()), (267.5, y.life), (344.4, y.earthquake)] {
        f.money(x, 203.5, n, 9.5);
    }

    // 摘要
    for (i, l) in w.remarks.lines().flat_map(|l| wrap(f.c.f, l, 7.0, 360.0)).take(4).enumerate() {
        f.c.text_at(f.ox + 48.0, 213.0 + 10.5 * i as f32, &l, 7.0, false, Align::Left, BLACK);
    }

    // 内訳（0 円の欄は空けておく）
    for (x, n) in
        [(127.9, w.life_new), (200.9, w.life_old), (274.5, w.medical_care), (348.1, w.pension_new), (X1, w.pension_old)]
    {
        if n > 0 {
            f.money(x, 272.5, n, 6.3);
        }
    }
    for (x, cy, n) in
        [(348.1, 324.5, w.national_pension), (X1, 324.5, w.old_long_term), (X1, 340.6, y.income_adjustment)]
    {
        if n > 0 {
            f.money(x, cy, n, 6.3);
        }
    }
    // 基礎控除の額は額に関わらず記載する
    f.money(348.1, 340.6, y.basic, 6.3);

    // 本人の区分
    for (on, x) in [
        (w.is_minor(), 35.3),
        (w.disability == Disability::Special, 126.1),
        (w.disability == Disability::General, 143.5),
        (y.single_status == SingleStatus::Widow, 160.9),
        (y.single_status == SingleStatus::SingleParent, 178.3),
        (y.working_student, 195.7),
        (w.hire_date.is_some(), 230.5),
    ] {
        if on {
            f.mark(x, 522.0);
        }
    }
    if let Some(d) = w.hire_date {
        draw_date(f, d, [265.8, 283.2, 300.5]);
    }
    if let Some(d) = w.birth_date {
        f.label(339.0, 522.0, era(d).0, 8.0);
        draw_date(f, d, [377.6, 395.1, 412.4]);
    }

    // 支払者
    if report {
        f.digit_cells(89.6, 225.2, 530.4, 547.9, 13, numbers.payer.as_deref());
    }
    let address = [payer.address1.trim(), payer.address2.trim()].join("　");
    f.fit(94.0, 560.9, 322.0, address.trim(), 9.0);
    f.fit(94.0, 581.4, 185.0, &payer.name, 10.0);
    f.fit(314.0, 582.5, 102.0, &payer.tel, 8.0);
}

fn draw_date(f: &mut Form, d: NaiveDate, xs: [f32; 3]) {
    for (x, n) in xs.into_iter().zip([era(d).1, d.month() as i32, d.day() as i32]) {
        f.label(x, 522.0, &n.to_string(), 8.0);
    }
}

/// 幅に収まるように文字単位で折り返す
fn wrap(fonts: &Fonts, text: &str, size: f32, width: f32) -> Vec<String> {
    let mut lines = vec![String::new()];
    for ch in text.trim().chars() {
        let last = lines.last_mut().expect("最初に 1 行入れている");
        last.push(ch);
        if fonts.regular.width(last, size) > width && last.chars().count() > 1 {
            last.pop();
            lines.push(ch.to_string());
        }
    }
    lines
}

// ---------------------------------------------------------------- 源泉徴収簿

pub fn render_ledger(w: &WageRecord, payer: &Profile, fonts: &Fonts) -> Result<Vec<u8>> {
    let y = w.compute()?;
    render_page(PAGE_H, PAGE_W, fonts, |c| draw_ledger(&mut Form { c, ox: 0.0 }, w, &y, payer))
}

/// マイナス（還付）は ▲ で表す
fn signed(n: i64) -> String {
    if n < 0 { format!("▲{}", comma(-n)) } else { comma(n) }
}

fn draw_ledger(f: &mut Form, w: &WageRecord, y: &YearEnd, payer: &Profile) {
    let title = format!("令和{}年分　給与所得に対する源泉徴収簿", reiwa(w.year));
    f.c.text_at(30.0, 22.0, &title, 14.0, true, Align::Left, BLACK);
    f.c.text_at(812.0, 27.0, &format!("支払者　{}", payer.name), 8.0, false, Align::Right, BLACK);

    // 受給者
    let (x0, x1) = (30.0, 812.0);
    f.c.rect_fill(x0, 46.0, 45.0, 30.0, GRAY_FILL);
    for (x, t) in [(150.0, 40.0), (405.0, 35.0), (660.0, 45.0)] {
        f.c.rect_fill(x, 46.0, t, 30.0, GRAY_FILL);
    }
    f.h(46.0, x0, x1);
    f.h(76.0, x0, x1);
    for x in [x0, 75.0, 150.0, 190.0, 405.0, 440.0, 660.0, 705.0, x1] {
        f.v(x, 46.0, 76.0);
    }
    f.label(52.5, 61.0, "職　名", 7.5);
    f.fit(79.0, 61.0, 67.0, &w.job_title, 8.0);
    f.label(170.0, 61.0, "住　所", 7.5);
    for (i, l) in wrap(f.c.f, &w.address, 7.5, 206.0).iter().take(2).enumerate() {
        f.c.text_at(194.0, 50.0 + 11.0 * i as f32, l, 7.5, false, Align::Left, BLACK);
    }
    f.label(422.5, 61.0, "氏　名", 7.5);
    f.fit(445.0, 53.0, 210.0, &w.kana, 6.5);
    f.fit(445.0, 66.5, 210.0, &w.name, 11.0);
    f.label(682.5, 61.0, "生年月日", 7.5);
    if let Some(d) = w.birth_date {
        let (e, n) = era(d);
        f.label(758.5, 61.0, &format!("{e}{n}年{}月{}日", d.month(), d.day()), 8.5);
    }

    draw_ledger_payments(f, w, y);
    draw_ledger_year_end(f, w, y);
    f.c.text_at(
        30.0,
        569.0,
        "甲欄・扶養親族等 0 人。年末調整の過不足は本年最後に支払う給与で精算（▲は還付）。この帳簿は提出せず、7 年間保管します。",
        7.0,
        false,
        Align::Left,
        BLACK,
    );
}

fn draw_ledger_payments(f: &mut Form, w: &WageRecord, y: &YearEnd) {
    let cols = [30.0, 58.0, 100.0, 165.0, 225.0, 290.0, 345.0, 405.0, 465.0];
    let (top, head, row) = (86.0, 28.0, 24.5);
    let last = w.last_payment();
    let bottom = top + head + row * 17.0;

    f.c.rect_fill(cols[0], top, cols[8] - cols[0], head, GRAY_FILL);
    for r in [12.0, 16.0] {
        f.c.rect_fill(cols[0], top + head + row * r, cols[8] - cols[0], row, GRAY_FILL);
    }
    f.h(top, cols[0], cols[8]);
    for r in 0..=17 {
        f.h(top + head + row * r as f32, cols[0], cols[8]);
    }
    for x in cols {
        f.v(x, top, bottom);
    }
    let heads = [
        "区分",
        "支　給\n月　日",
        "総支給金額",
        "社会保険\n料等の\n控除額",
        "社会保険料等\n控除後の\n給与等の金額",
        "算出税額",
        "年末調整に\nよる過不足\n税額",
        "差引徴収税額",
    ];
    for (i, h) in heads.iter().enumerate() {
        f.label((cols[i] + cols[i + 1]) / 2.0, top + head / 2.0, h, 6.8);
    }

    let mut draw_row = |r: usize, label: &str, p: &Payment, settle: Option<i64>| {
        let cy = top + head + row * (r as f32 + 0.5);
        f.label((cols[0] + cols[1]) / 2.0, cy, label, 8.0);
        if p.amount == 0 && p.social_insurance == 0 && p.tax == 0 {
            return;
        }
        if let Some(d) = p.pay_date {
            f.label((cols[1] + cols[2]) / 2.0, cy, &format!("{}・{}", d.month(), d.day()), 8.0);
        }
        let texts = [
            Some(comma(p.amount)),
            Some(comma(p.social_insurance)),
            Some(comma(p.amount - p.social_insurance)),
            Some(comma(p.tax)),
            settle.map(signed),
            Some(signed(p.tax + settle.unwrap_or(0))),
        ];
        for (i, t) in texts.iter().enumerate() {
            if let Some(t) = t {
                f.c.text_at(cols[i + 3] - 5.0, cy - 4.25, t, 8.5, false, Align::Right, BLACK);
            }
        }
    };
    let settle = |is_bonus: bool, i: usize| (last == Some((is_bonus, i))).then(|| y.settlement());
    let total = |s: crate::payroll::PaySum| Payment {
        pay_date: None,
        amount: s.amount,
        social_insurance: s.social_insurance,
        tax: s.tax,
    };
    let total_settle = |is_bonus: bool| last.filter(|l| l.0 == is_bonus).map(|_| y.settlement());
    for (i, p) in w.salaries.iter().enumerate() {
        draw_row(i, &format!("{}月", i + 1), p, settle(false, i));
    }
    draw_row(12, "計", &total(y.salary), total_settle(false));
    for i in 0..3 {
        let empty = Payment::default();
        draw_row(13 + i, "賞与", w.bonuses.get(i).unwrap_or(&empty), settle(true, i));
    }
    draw_row(16, "計", &total(y.bonus), total_settle(true));
}

fn draw_ledger_year_end(f: &mut Form, w: &WageRecord, y: &YearEnd) {
    let (x0, xn, xm, x1) = (480.0, 662.0, 678.0, 812.0);
    let (xt, top, row) = (745.0, 86.0, 18.4);
    // (見出し, 金額欄の番号, 金額, 税額欄の番号, 税額)。㉑以降の番号は様式の丸数字と同じ
    let empty = ("", None);
    let settle_label = if y.settlement() < 0 {
        "差引超過額（還付）㉖−⑧"
    } else {
        "差引不足額（徴収）㉖−⑧"
    };
    type Cell<'t> = (&'t str, Option<i64>);
    let rows: [(&str, Cell, Cell); 23] = [
        ("給料・手当等", ("①", Some(y.salary.amount)), ("③", Some(y.salary.tax))),
        ("賞与等", ("④", Some(y.bonus.amount)), ("⑥", Some(y.bonus.tax))),
        ("計", ("⑦", Some(y.gross)), ("⑧", Some(y.withheld))),
        ("給与所得控除後の給与等の金額", ("⑨", Some(y.salary_income)), empty),
        ("所得金額調整控除額", ("⑩", Some(y.income_adjustment)), empty),
        ("給与所得控除後の給与等の金額（調整控除後）", ("⑪", Some(y.adjusted_income)), empty),
        ("社会保険料等　給与等からの控除分", ("⑫", Some(y.deducted_social)), empty),
        ("　　〃　　　　申告による社会保険料", ("⑬", Some(y.declared_social)), empty),
        ("　　〃　　　　申告による小規模企業共済等掛金", ("⑭", Some(y.mutual_aid)), empty),
        ("生命保険料の控除額", ("⑮", Some(y.life)), empty),
        ("地震保険料の控除額", ("⑯", Some(y.earthquake)), empty),
        ("配偶者（特別）控除額", ("⑰", Some(0)), empty),
        ("特定親族特別控除額", ("⑱", Some(0)), empty),
        ("扶養控除額及び障害者等の控除額の合計額", ("⑲", Some(y.personal)), empty),
        ("基礎控除額", ("⑳", Some(y.basic)), empty),
        ("所得控除額の合計額", ("㉑", Some(y.deductions)), empty),
        ("差引課税給与所得金額・算出所得税額", ("㉒", Some(y.taxable)), ("㉓", Some(y.income_tax))),
        ("住宅借入金等特別控除額", empty, ("㉔", Some(0))),
        ("年調所得税額（㉓−㉔）", empty, ("㉕", Some(y.income_tax))),
        ("年調年税額（㉕×102.1%、100円未満切捨て）", empty, ("㉖", Some(y.annual_tax))),
        (settle_label, empty, ("㉗", Some(y.settlement().abs()))),
        ("⑬のうち国民年金保険料等の金額", ("", Some(w.national_pension)), empty),
        ("旧長期損害保険料支払額", ("", Some(w.old_long_term)), empty),
    ];
    let bottom = top + row * (rows.len() as f32 + 1.0);
    f.c.rect_fill(x0, top, x1 - x0, row, GRAY_FILL);
    for r in [3, 16, 20, 21] {
        f.c.rect_fill(x0, top + row * r as f32, x1 - x0, row, GRAY_FILL);
    }
    for r in 0..=rows.len() + 1 {
        f.h(top + row * r as f32, x0, x1);
    }
    for x in [x0, xn, xt, x1] {
        f.v(x, top, bottom);
    }
    f.label((x0 + xn) / 2.0, top + row / 2.0, "年末調整", 8.0);
    f.label((xn + xt) / 2.0, top + row / 2.0, "金　額", 8.0);
    f.label((xt + x1) / 2.0, top + row / 2.0, "税　額", 8.0);
    for (i, (label, amount, tax)) in rows.iter().enumerate() {
        let cy = top + row * (i as f32 + 1.5);
        f.fit(x0 + 5.0, cy, xn - x0 - 10.0, label, 7.8);
        for (mark, value, nx, right) in [(amount.0, amount.1, xm - 8.0, xt), (tax.0, tax.1, xt + 8.0, x1)] {
            f.label(nx, cy, mark, 8.0);
            if let Some(n) = value {
                f.money(right, cy, n, 8.5);
            }
        }
    }

    let mut notes = Vec::new();
    if w.disability != Disability::None {
        notes.push(w.disability.label());
    }
    if y.single_status != SingleStatus::None {
        notes.push(y.single_status.label());
    }
    if y.working_student {
        notes.push("勤労学生");
    }
    if !notes.is_empty() {
        f.fit(x0, bottom + 8.0, x1 - x0, &format!("⑲の内訳: 本人が {}", notes.join("・")), 7.5);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_do_not_contain_spaces_or_separators() {
        let w = WageRecord { name: "見本　花/子".into(), ..WageRecord::default() };
        assert_eq!(slip_file_name(&w), "給与支払報告書_源泉徴収票_2026_見本花子.pdf");
        assert_eq!(ledger_file_name(&w), "源泉徴収簿_2026_見本花子.pdf");
    }

    #[test]
    fn signed_uses_triangle_for_refund() {
        assert_eq!(signed(-1_234), "▲1,234");
        assert_eq!(signed(0), "0");
    }
}
