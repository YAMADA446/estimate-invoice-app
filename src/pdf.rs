//! 見積書・請求書の PDF 出力（A4 縦、座標は pt・左上原点）。
//! レイアウトは添付のサンプル帳票を基準にしている。

use std::sync::Arc;

use anyhow::{Context, Result, anyhow};
use krilla::Document as PdfDocument;
use krilla::color::rgb;
use krilla::geom::{PathBuilder, Point, Rect};
use krilla::num::NormalizedF32;
use krilla::page::PageSettings;
use krilla::paint::{Fill, Stroke, StrokeDash};
use krilla::surface::Surface;
use krilla::text::{Font, TextDirection};

use crate::model::{DocKind, Document, Profile, comma, jp_date, qty, yen};

pub(crate) const PAGE_W: f32 = 595.28;
pub(crate) const PAGE_H: f32 = 841.89;

// ---------------------------------------------------------------- fonts

#[derive(Clone)]
pub struct FontFace {
    font: Font,
    data: Arc<Vec<u8>>,
    index: u32,
}

impl FontFace {
    fn load(path: &str, index: u32) -> Result<Self> {
        let data = Arc::new(std::fs::read(path).with_context(|| format!("フォントを読み込めません: {path}"))?);
        let font = Font::new(data.clone().into(), index).ok_or_else(|| anyhow!("フォントを解析できません: {path}"))?;
        Ok(Self { font, data, index })
    }

    /// 文字列の幅（pt）
    pub fn width(&self, text: &str, size: f32) -> f32 {
        let Ok(face) = ttf_parser::Face::parse(&self.data, self.index) else {
            return text.chars().count() as f32 * size;
        };
        let upem = face.units_per_em() as f32;
        text.chars()
            .map(|c| {
                face.glyph_index(c)
                    .and_then(|g| face.glyph_hor_advance(g))
                    .map(|a| a as f32 / upem * size)
                    .unwrap_or(size)
            })
            .sum()
    }
}

pub struct Fonts {
    pub regular: FontFace,
    pub bold: FontFace,
}

const REGULAR_CANDIDATES: &[&str] = &[
    "/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc",
    "/System/Library/Fonts/Hiragino Sans GB.ttc",
    "/Library/Fonts/Arial Unicode.ttf",
];
const BOLD_CANDIDATES: &[&str] =
    &["/System/Library/Fonts/ヒラギノ角ゴシック W6.ttc", "/System/Library/Fonts/ヒラギノ角ゴシック W5.ttc"];

impl Fonts {
    /// 環境変数 PDF_FONT_REGULAR / PDF_FONT_BOLD で上書き可能
    pub fn load_system() -> Result<Self> {
        let regular = pick("PDF_FONT_REGULAR", REGULAR_CANDIDATES)
            .ok_or_else(|| anyhow!("日本語フォントが見つかりません（PDF_FONT_REGULAR で指定してください）"))?;
        let regular = FontFace::load(&regular, 0)?;
        let bold = match pick("PDF_FONT_BOLD", BOLD_CANDIDATES) {
            Some(p) => FontFace::load(&p, 0)?,
            None => regular.clone(),
        };
        Ok(Self { regular, bold })
    }
}

fn pick(env: &str, candidates: &[&str]) -> Option<String> {
    if let Ok(p) = std::env::var(env)
        && std::path::Path::new(&p).exists()
    {
        return Some(p);
    }
    candidates.iter().find(|p| std::path::Path::new(p).exists()).map(|s| s.to_string())
}

// ---------------------------------------------------------------- drawing helpers

#[derive(Clone, Copy)]
pub(crate) enum Align {
    Left,
    Center,
    Right,
}

pub(crate) const BLACK: (u8, u8, u8) = (0x22, 0x22, 0x22);
pub(crate) const GRAY_FILL: (u8, u8, u8) = (0xe6, 0xe6, 0xe6);
const LINE: (u8, u8, u8) = (0x55, 0x55, 0x55);
const SEAL_RED: (u8, u8, u8) = (0xe0, 0x3c, 0x3c);

fn color((r, g, b): (u8, u8, u8)) -> rgb::Color {
    rgb::Color::new(r, g, b)
}

pub(crate) struct Canvas<'a, 'b> {
    s: &'a mut Surface<'b>,
    pub(crate) f: &'a Fonts,
}

// 描画プリミティブは座標・サイズ・色を引数に素直に並べるほうが読みやすいため許可する
#[allow(clippy::too_many_arguments)]
impl Canvas<'_, '_> {
    fn fill(&mut self, c: (u8, u8, u8)) {
        self.s.set_stroke(None);
        self.s.set_fill(Some(Fill { paint: color(c).into(), opacity: NormalizedF32::ONE, rule: Default::default() }));
    }

    fn stroke(&mut self, c: (u8, u8, u8), width: f32, dashed: bool) {
        self.s.set_fill(None);
        self.s.set_stroke(Some(Stroke {
            paint: color(c).into(),
            width,
            dash: dashed.then(|| StrokeDash { array: vec![1.0, 1.5], offset: 0.0 }),
            ..Default::default()
        }));
    }

    /// y はテキストの上端
    pub(crate) fn text_at(
        &mut self,
        x: f32,
        y: f32,
        text: &str,
        size: f32,
        bold: bool,
        align: Align,
        c: (u8, u8, u8),
    ) -> f32 {
        if text.is_empty() {
            return 0.0;
        }
        let face = if bold { &self.f.bold } else { &self.f.regular };
        let w = face.width(text, size);
        let x = match align {
            Align::Left => x,
            Align::Center => x - w / 2.0,
            Align::Right => x - w,
        };
        let font = face.font.clone();
        self.fill(c);
        self.s.draw_text(Point::from_xy(x, y + size * 0.88), font, size, text, false, TextDirection::Auto);
        w
    }

    fn text(&mut self, x: f32, y: f32, text: &str, size: f32) -> f32 {
        self.text_at(x, y, text, size, false, Align::Left, BLACK)
    }

    /// セル内で縦中央揃え
    fn cell_text(&mut self, x0: f32, x1: f32, y0: f32, h: f32, text: &str, size: f32, align: Align) {
        let pad = 5.0;
        let y = y0 + (h - size) / 2.0;
        let x = match align {
            Align::Left => x0 + pad,
            Align::Center => (x0 + x1) / 2.0,
            Align::Right => x1 - pad,
        };
        self.text_at(x, y, text, size, false, align, BLACK);
    }

    pub(crate) fn rect_fill(&mut self, x: f32, y: f32, w: f32, h: f32, c: (u8, u8, u8)) {
        if let Some(r) = Rect::from_xywh(x, y, w, h) {
            let mut pb = PathBuilder::new();
            pb.push_rect(r);
            if let Some(p) = pb.finish() {
                self.fill(c);
                self.s.draw_path(&p);
            }
        }
    }

    pub(crate) fn rect_stroke(&mut self, x: f32, y: f32, w: f32, h: f32, width: f32) {
        if let Some(r) = Rect::from_xywh(x, y, w, h) {
            let mut pb = PathBuilder::new();
            pb.push_rect(r);
            if let Some(p) = pb.finish() {
                self.stroke(LINE, width, false);
                self.s.draw_path(&p);
            }
        }
    }

    pub(crate) fn line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, width: f32, dashed: bool, c: (u8, u8, u8)) {
        let mut pb = PathBuilder::new();
        pb.move_to(x0, y0);
        pb.line_to(x1, y1);
        if let Some(p) = pb.finish() {
            self.stroke(c, width, dashed);
            self.s.draw_path(&p);
        }
    }

    pub(crate) fn circle(&mut self, cx: f32, cy: f32, r: f32, width: f32, c: (u8, u8, u8)) {
        const K: f32 = 0.552_284_8;
        let k = r * K;
        let mut pb = PathBuilder::new();
        pb.move_to(cx + r, cy);
        pb.cubic_to(cx + r, cy + k, cx + k, cy + r, cx, cy + r);
        pb.cubic_to(cx - k, cy + r, cx - r, cy + k, cx - r, cy);
        pb.cubic_to(cx - r, cy - k, cx - k, cy - r, cx, cy - r);
        pb.cubic_to(cx + k, cy - r, cx + r, cy - k, cx + r, cy);
        pb.close();
        if let Some(p) = pb.finish() {
            self.stroke(c, width, false);
            self.s.draw_path(&p);
        }
    }

    /// 丸印（文字を縦書きで最大 3 文字）
    fn seal(&mut self, cx: f32, cy: f32, text: &str) {
        let chars: Vec<char> = text.chars().take(3).collect();
        if chars.is_empty() {
            return;
        }
        let r = 12.5;
        self.circle(cx, cy, r, 0.9, SEAL_RED);
        let n = chars.len() as f32;
        let size = if n <= 1.0 { 13.0 } else { (2.0 * r * 0.78) / n };
        let top = cy - size * n / 2.0;
        for (i, ch) in chars.iter().enumerate() {
            self.text_at(
                cx,
                top + size * i as f32 - size * 0.04,
                &ch.to_string(),
                size,
                false,
                Align::Center,
                SEAL_RED,
            );
        }
    }

    /// 枠付きの表グリッド（外枠＋縦線）
    fn grid(&mut self, cols: &[f32], y0: f32, row_h: f32, rows: usize, dashed_cols: &[usize]) {
        let x0 = cols[0];
        let x1 = *cols.last().unwrap();
        let y1 = y0 + row_h * rows as f32;
        for r in 0..=rows {
            let y = y0 + row_h * r as f32;
            self.line(x0, y, x1, y, 0.8, false, LINE);
        }
        for (i, &x) in cols.iter().enumerate() {
            let dashed = dashed_cols.contains(&i);
            self.line(x, y0, x, y1, if dashed { 0.6 } else { 0.8 }, dashed, LINE);
        }
    }
}

fn split_lines(s: &str) -> impl Iterator<Item = &str> {
    s.lines()
}

/// 注文番号の印字内容。空なら何も印字しない
fn order_number_text(d: &Document) -> Option<String> {
    let number = d.order_number.trim();
    (!number.is_empty()).then(|| format!("注文番号: {number}"))
}

// ---------------------------------------------------------------- public API

pub fn render(doc: &Document, profile: &Profile, fonts: &Fonts) -> Result<Vec<u8>> {
    render_page(PAGE_W, PAGE_H, fonts, |c| match doc.kind {
        DocKind::Estimate => draw_estimate(c, doc, profile),
        DocKind::Invoice => draw_invoice(c, doc, profile),
    })
}

/// 1 ページの PDF を作る
pub(crate) fn render_page(w: f32, h: f32, fonts: &Fonts, draw: impl FnOnce(&mut Canvas)) -> Result<Vec<u8>> {
    let mut pdf = PdfDocument::new();
    let mut page = pdf.start_page_with(PageSettings::from_wh(w, h).unwrap());
    {
        let mut surface = page.surface();
        draw(&mut Canvas { s: &mut surface, f: fonts });
        surface.finish();
    }
    page.finish();
    pdf.finish().map_err(|e| anyhow!("PDF 生成に失敗しました: {e:?}"))
}

/// 既定のファイル名（例: 見積書_EST-20260918-Y1.pdf / 請求書_INV-20261030-Y1_見本太郎.pdf）
pub fn default_file_name(doc: &Document, profile: &Profile) -> String {
    let name: String = profile.name.chars().filter(|c| !c.is_whitespace()).collect();
    match doc.kind {
        DocKind::Estimate => format!("見積書_{}.pdf", doc.doc_number),
        DocKind::Invoice => format!("請求書_{}_{}.pdf", doc.doc_number, name),
    }
}

// ---------------------------------------------------------------- 見積書

fn draw_estimate(c: &mut Canvas, d: &Document, p: &Profile) {
    let t = d.totals();
    let base = 10.0;

    // 右上: 発行日 / 見積番号
    c.text_at(446.0, 32.0, "発行日：", base, false, Align::Right, BLACK);
    c.text(459.0, 32.0, &jp_date(d.issue_date), base);
    c.text_at(446.0, 51.0, "見積番号：", base, false, Align::Right, BLACK);
    c.text(459.0, 51.0, &d.doc_number, base);

    // タイトル
    c.text_at(PAGE_W / 2.0, 72.0, "御 見 積 書", 22.0, false, Align::Center, BLACK);

    // 宛先
    let w = c.text(29.0, 130.0, &d.client_name, 10.5);
    c.text(29.0 + w + 16.0, 129.0, &d.client_honorific, 12.0);
    if !d.client_postal_code.is_empty() {
        c.text(29.0, 152.0, &format!("〒{}", d.client_postal_code), base);
    }
    c.text(29.0, 170.0, &d.client_address1, base);
    c.text(29.0, 188.0, &d.client_address2, base);
    if let Some(text) = order_number_text(d) {
        c.text(29.0, 206.0, &text, base);
    }
    c.text(29.0, 226.0, "下記の通り、御見積り申し上げます。", base);

    // 発行者
    draw_issuer_block(c, p, 340.0, 130.0);

    // 有効期限
    c.text(44.0, 262.0, &format!("有効期限：  {}", d.valid_period), base);

    // 合計金額ボックス
    let (bx0, bx1, by, bh, split) = (26.0, 276.0, 285.0, 37.0, 102.0);
    c.rect_fill(bx0, by, split - bx0, bh, GRAY_FILL);
    c.rect_stroke(bx0, by, bx1 - bx0, bh, 1.0);
    c.line(split, by, split, by + bh, 1.0, false, LINE);
    c.text_at((bx0 + split) / 2.0, by + (bh - 13.0) / 2.0, "合計金額", 13.0, false, Align::Center, BLACK);
    c.text_at(225.0, by + (bh - 14.0) / 2.0, &yen(t.total()), 14.0, false, Align::Right, BLACK);
    c.text(231.0, by + (bh - 9.0) / 2.0, "(税込)", 9.0);

    // 明細
    let cols = [26.0, 238.0, 276.0, 337.0, 412.0, 448.0, 571.0];
    let qty_split = 313.0;
    let head_y = 338.0;
    let head_h = 26.0;
    let area_h = 154.0; // 6 行分
    let rows = d.items.len().max(6);
    let row_h = area_h / rows as f32;
    let fs = if rows > 8 { (row_h * 0.55).clamp(7.0, base) } else { base };

    c.rect_fill(cols[0], head_y, cols[6] - cols[0], head_h, GRAY_FILL);
    c.grid(&cols, head_y, head_h, 1, &[1]);
    let heads = ["内　　容", "軽減", "数量(単位)", "単価(税抜)", "税率", "金額(税抜)"];
    for (i, h) in heads.iter().enumerate() {
        c.cell_text(cols[i], cols[i + 1], head_y, head_h, h, base, Align::Center);
    }
    let body_y = head_y + head_h;
    c.grid(&cols, body_y, row_h, rows, &[1]);
    for r in 0..rows {
        let y = body_y + row_h * r as f32;
        c.line(qty_split, y, qty_split, y + row_h, 0.6, true, LINE);
    }
    for (r, it) in d.items.iter().enumerate() {
        let y = body_y + row_h * r as f32;
        c.cell_text(cols[0] + 5.0, cols[1], y, row_h, &d.fill(&it.description), fs, Align::Left);
        if it.is_reduced() {
            c.cell_text(cols[1], cols[2], y, row_h, "※", fs, Align::Center);
        }
        c.cell_text(cols[2], qty_split, y, row_h, &qty(it.quantity), fs, Align::Right);
        c.cell_text(qty_split, cols[3], y, row_h, &it.unit, fs, Align::Center);
        c.cell_text(cols[3], cols[4], y, row_h, &yen(it.unit_price), fs, Align::Right);
        c.cell_text(cols[4], cols[5], y, row_h, &format!("{}%", it.tax_rate), fs, Align::Center);
        c.cell_text(cols[5], cols[6], y, row_h, &yen(it.amount()), fs, Align::Right);
    }

    // 税別内訳
    let tb = [26.0, 102.0, 189.0, 276.0];
    let tr_h = 25.7;
    let label_y = 526.0;
    for (i, h) in ["税別内訳", "小計(税抜金額)", "小計(税のみ)"].iter().enumerate() {
        c.text_at((tb[i] + tb[i + 1]) / 2.0, label_y, h, 9.5, false, Align::Center, BLACK);
    }
    let ty = 543.0;
    c.rect_fill(tb[0], ty, tb[1] - tb[0], tr_h * 2.0, GRAY_FILL);
    c.grid(&tb, ty, tr_h, 2, &[]);
    let rows_tax = [("10%対象分", t.subtotal_10, t.tax_10), ("8%対象分", t.subtotal_8, t.tax_8)];
    for (i, (label, sub, tax)) in rows_tax.iter().enumerate() {
        let y = ty + tr_h * i as f32;
        c.cell_text(tb[0], tb[1], y, tr_h, label, base, Align::Center);
        c.cell_text(tb[1], tb[2], y, tr_h, &yen(*sub), base, Align::Right);
        c.cell_text(tb[2], tb[3], y, tr_h, &yen(*tax), base, Align::Right);
    }

    // 小計・消費税・合計
    let sc = [337.0, 448.0, 571.0];
    let sy = 518.0;
    c.rect_fill(sc[0], sy, sc[1] - sc[0], tr_h * 3.0, GRAY_FILL);
    c.grid(&sc, sy, tr_h, 3, &[]);
    for (i, (label, v)) in [("小計", t.subtotal()), ("消費税", t.tax()), ("合計", t.total())].iter().enumerate()
    {
        let y = sy + tr_h * i as f32;
        c.cell_text(sc[0], sc[1], y, tr_h, label, base, Align::Center);
        c.cell_text(sc[1], sc[2], y, tr_h, &yen(*v), base, Align::Right);
    }

    // 備考
    let (nx0, nx1, ny0, ny1) = (26.0, 571.0, 620.0, 818.0);
    c.rect_stroke(nx0, ny0, nx1 - nx0, ny1 - ny0, 1.0);
    c.line(nx0, ny0 + 26.0, nx1, ny0 + 26.0, 0.8, false, LINE);
    c.cell_text(nx0, nx1, ny0, 26.0, "備　　考", base, Align::Center);
    let mut y = ny0 + 31.0;
    for line in split_lines(&d.notes) {
        if y + base > ny1 - 3.0 {
            break;
        }
        c.text(nx0 + 4.0, y, line, base);
        y += 14.6;
    }
}

fn draw_issuer_block(c: &mut Canvas, p: &Profile, x: f32, y: f32) {
    let base = 10.0;
    let w = c.text(x, y, &p.name, 10.5);
    if !p.seal_text.trim().is_empty() {
        c.seal(x + w + 14.0, y + 5.0, p.seal_text.trim());
    }
    let mut lines: Vec<String> = Vec::new();
    if !p.postal_code.is_empty() {
        lines.push(format!("〒{}", p.postal_code));
    }
    lines.push(p.address1.clone());
    lines.push(p.address2.clone());
    if !p.registration_number.is_empty() {
        lines.push(format!("登録番号：{}", p.registration_number));
    }
    if !p.tel.is_empty() {
        lines.push(format!("TEL：{}", p.tel));
    }
    for (i, l) in lines.iter().enumerate() {
        c.text(x, y + 22.0 + 18.4 * i as f32, l, base);
    }
}

// ---------------------------------------------------------------- 請求書

fn draw_invoice(c: &mut Canvas, d: &Document, p: &Profile) {
    let t = d.totals();
    let base = 9.0;

    // タイトル
    c.text_at(188.0, 66.0, "請求書", 22.0, false, Align::Center, BLACK);

    // 宛先（下線付き）
    let to = format!("{} {}", d.client_name, d.client_honorific);
    let w = c.text(63.0, 104.0, &to, 12.0);
    c.line(63.0, 120.0, 63.0 + w, 120.0, 0.7, false, BLACK);

    if !d.subject.is_empty() {
        c.text(63.0, 138.0, &format!("件名 : {}", d.fill(&d.subject)), base);
    }
    if let Some(text) = order_number_text(d) {
        c.text(63.0, 152.0, &text, base);
    }
    c.text(63.0, 166.0, "下記のとおりご請求申し上げます。", base);
    let amount = format!("ご請求金額 ¥{}-", comma(t.total()));
    let w = c.text(63.0, 180.0, &amount, 11.5);
    c.line(63.0, 194.0, 63.0 + w, 194.0, 0.7, false, BLACK);
    if let Some(due) = d.payment_due {
        c.text(63.0, 199.0, &format!("お支払い期限 : {}", jp_date(due)), base);
    }

    // 右側: 日付・番号・発行者・口座
    let rx = 327.0;
    c.text(rx, 56.0, &jp_date(d.issue_date), base);
    c.text(rx, 70.0, &format!("請求番号: {}", d.doc_number), base);
    let mut y = 101.0;
    let step = 17.8;
    if !p.postal_code.is_empty() {
        c.text(rx, y, &format!("〒{}", p.postal_code), base);
    }
    y += step;
    for l in [&p.address1, &p.address2] {
        c.text(rx, y, l, base);
        y += step;
    }
    let w = c.text(rx, y, &p.name, base);
    if !p.seal_text.trim().is_empty() {
        c.seal(rx + w + 18.0, y + 4.0, p.seal_text.trim());
    }
    y += step * 2.0;
    if !p.bank_info.trim().is_empty() {
        c.text(rx, y, "口座番号：", base);
        y += step;
        for l in split_lines(&p.bank_info) {
            c.text(rx, y, l, base);
            y += step;
        }
        y += step * 0.8;
    }
    if !p.registration_number.is_empty() {
        c.text(rx, y.max(259.0), &format!("登録番号：{}", p.registration_number), base);
    }

    // 明細
    let cols = [52.0, 325.0, 378.0, 447.0, 536.0];
    let head_y = 291.0;
    let head_h = 17.0;
    let area_h = 132.0; // 10 行分
    let rows = d.items.len().max(10);
    let row_h = area_h / rows as f32;
    let fs = if rows > 10 { (row_h * 0.7).clamp(6.5, base) } else { base };

    c.rect_fill(cols[0], head_y, cols[4] - cols[0], head_h, GRAY_FILL);
    c.grid(&cols, head_y, head_h, 1, &[]);
    for (i, h) in ["品番・品名", "数量", "単価", "金額"].iter().enumerate() {
        c.text_at((cols[i] + cols[i + 1]) / 2.0, head_y + (head_h - base) / 2.0, h, base, true, Align::Center, BLACK);
    }
    let body_y = head_y + head_h;
    c.grid(&cols, body_y, row_h, rows, &[]);
    for (r, it) in d.items.iter().enumerate() {
        let y = body_y + row_h * r as f32;
        let desc = d.fill(&it.description);
        let desc = if it.is_reduced() { format!("{desc} ※") } else { desc };
        c.cell_text(cols[0], cols[1], y, row_h, &desc, fs, Align::Left);
        c.cell_text(cols[1], cols[2], y, row_h, &format!("{} {}", qty(it.quantity), it.unit), fs, Align::Center);
        c.cell_text(cols[2], cols[3], y, row_h, &comma(it.unit_price), fs, Align::Right);
        c.cell_text(cols[3], cols[4], y, row_h, &comma(it.amount()), fs, Align::Right);
    }

    // 小計・消費税・合計（8% があるときは税率別に表示）
    let mut sums: Vec<(String, i64)> = vec![("小計".into(), t.subtotal())];
    if t.subtotal_8 > 0 {
        sums.push(("10%対象".into(), t.subtotal_10));
        sums.push(("消費税 (10%)".into(), t.tax_10));
        sums.push(("8%対象 (※軽減税率)".into(), t.subtotal_8));
        sums.push(("消費税 (8%)".into(), t.tax_8));
    } else {
        sums.push(("消費税 (10%)".into(), t.tax_10));
    }
    sums.push(("合計".into(), t.total()));
    let sc = [325.0, 447.0, 536.0];
    let sh = 14.0;
    let sy = body_y + area_h;
    c.grid(&sc, sy, sh, sums.len(), &[]);
    for (i, (label, v)) in sums.iter().enumerate() {
        let y = sy + sh * i as f32;
        c.cell_text(sc[0], sc[1], y, sh, label, base, Align::Left);
        c.cell_text(sc[1], sc[2], y, sh, &comma(*v), base, Align::Right);
    }

    // 備考
    let mut y = sy + sh * sums.len() as f32 + 4.0;
    let mut notes: Vec<&str> = split_lines(&d.notes).collect();
    if t.subtotal_8 > 0 {
        notes.insert(0, "「※」は軽減税率対象品目です");
    }
    if !notes.is_empty() {
        c.text(54.0, y, "【備考】", base);
        y += 13.5;
        for l in notes {
            if y > PAGE_H - 30.0 {
                break;
            }
            c.text(54.0, y, l, base);
            y += 13.5;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blank_order_number_is_not_printed() {
        let day = chrono::NaiveDate::from_ymd_opt(2026, 10, 30).unwrap();
        let mut d = Document::new(DocKind::Invoice, day, &Profile::default());
        assert_eq!(order_number_text(&d), None);
        d.order_number = " 　".into();
        assert_eq!(order_number_text(&d), None);
        d.order_number = " PO-SAMPLE-001 ".into();
        assert_eq!(order_number_text(&d).as_deref(), Some("注文番号: PO-SAMPLE-001"));
    }
}
