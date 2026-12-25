//! GUI（egui / eframe）

use chrono::{Local, NaiveDate};
use eframe::egui::{self, Color32, RichText};

use crate::db::{DB_PATH_ENV, Db, DocSummary, SETTING_PDF_DIR, default_db_path};
use crate::model::{Client, DocKind, Document, Item, PLACEHOLDER_HELP, Profile, comma, fill_date_placeholders, yen};
use crate::payroll::WageRecord;
use crate::pdf::{self, Fonts};

mod wage;
use wage::WageEditor;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Estimates,
    Invoices,
    Wages,
    Clients,
    Profile,
}

impl Tab {
    fn kind(self) -> Option<DocKind> {
        match self {
            Tab::Estimates => Some(DocKind::Estimate),
            Tab::Invoices => Some(DocKind::Invoice),
            _ => None,
        }
    }
}

struct Editor {
    doc: Document,
    /// 比較の基準（保存済みの内容、または新規作成・複製した直後の内容）
    baseline: Document,
    /// DB に保存済みか
    persisted: bool,
    issue_text: String,
    due_text: String,
    confirm_delete: bool,
}

impl Editor {
    fn new(doc: Document, persisted: bool) -> Self {
        Self {
            issue_text: doc.issue_date.format("%Y-%m-%d").to_string(),
            due_text: doc.payment_due.map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or_default(),
            baseline: doc.clone(),
            persisted,
            doc,
            confirm_delete: false,
        }
    }

    /// 基準から変更があるか（保存前の日付入力欄も含む）
    fn dirty(&self) -> bool {
        if self.doc != self.baseline {
            return true;
        }
        if parse_date(&self.issue_text) != Some(self.baseline.issue_date) {
            return true;
        }
        let due = if self.due_text.trim().is_empty() { Some(None) } else { parse_date(&self.due_text).map(Some) };
        due != Some(self.baseline.payment_due)
    }

    fn mark_saved(&mut self) {
        self.baseline = self.doc.clone();
        self.persisted = true;
    }
}

/// 編集中の帳票から離れる操作（未保存なら確認してから実行する）
#[derive(Clone, Copy)]
enum Nav {
    Tab(Tab),
    Open(i32),
    New(DocKind),
    OpenWage(i32),
    NewWage,
    Quit,
}

pub struct App {
    db: Option<Db>,
    db_error: Option<String>,
    pdf_fonts: Option<Fonts>,
    tab: Tab,
    profile: Profile,
    profile_edit: Profile,
    clients: Vec<Client>,
    client_edit: Client,
    client_confirm_delete: bool,
    list: Vec<DocSummary>,
    editor: Option<Editor>,
    wages: Vec<WageRecord>,
    wage_editor: Option<WageEditor>,
    /// 未保存の確認待ちの移動
    pending_nav: Option<Nav>,
    /// 確認済みで、次の終了要求はそのまま通す
    allow_close: bool,
    ctx: egui::Context,
    status: Option<(String, bool)>,
}

fn today() -> NaiveDate {
    Local::now().date_naive()
}

/// macOS のダークモードに関わらず明るめで、まぶしすぎない配色（生成りのグレーを基調に、コントラストを抑える）
fn setup_light_theme(ctx: &egui::Context) {
    let rgb = Color32::from_rgb;
    ctx.set_theme(egui::Theme::Light);
    ctx.style_mut_of(egui::Theme::Light, |style| {
        let v = &mut style.visuals;
        v.panel_fill = rgb(232, 230, 225);
        v.window_fill = rgb(238, 236, 231);
        v.window_stroke = egui::Stroke::new(1.0, rgb(196, 192, 184));
        v.extreme_bg_color = rgb(244, 243, 239); // 入力欄の背景
        v.faint_bg_color = rgb(224, 222, 216); // 表の縞模様など
        v.selection.bg_fill = rgb(188, 204, 220);
        v.selection.stroke = egui::Stroke::new(1.0, rgb(52, 82, 112));

        let w = &mut v.widgets;
        w.noninteractive.bg_fill = v.panel_fill;
        w.noninteractive.weak_bg_fill = v.panel_fill;
        w.noninteractive.bg_stroke = egui::Stroke::new(1.0, rgb(204, 200, 192)); // 区切り線・枠
        w.noninteractive.fg_stroke = egui::Stroke::new(1.0, rgb(58, 56, 52)); // 本文の文字
        for (state, fill) in [
            (&mut w.inactive, rgb(216, 213, 206)),
            (&mut w.hovered, rgb(205, 201, 193)),
            (&mut w.active, rgb(192, 188, 180)),
            (&mut w.open, rgb(210, 207, 200)),
        ] {
            state.bg_fill = fill;
            state.weak_bg_fill = fill;
        }
        w.inactive.fg_stroke = egui::Stroke::new(1.0, rgb(50, 48, 44));
    });
}

/// 「書類」フォルダ（~/Documents）
fn documents_dir() -> Option<std::path::PathBuf> {
    std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join("Documents"))
}

/// 幅を固定した 1 行の入力欄。
/// Grid の最終列以外では `desired_width` が直前の列幅（初期値 40pt）に抑えられるため、`min_size` でも幅を指定する。
fn text_field(text: &mut String, width: f32) -> egui::TextEdit<'_> {
    egui::TextEdit::singleline(text).desired_width(width).min_size(egui::vec2(width, 0.0))
}

fn parse_date(s: &str) -> Option<NaiveDate> {
    let s = s.trim().replace('/', "-");
    NaiveDate::parse_from_str(&s, "%Y-%m-%d").ok()
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        crate::setup_ui_fonts(&cc.egui_ctx);
        setup_light_theme(&cc.egui_ctx);
        let mut app = Self::empty(cc.egui_ctx.clone());
        app.open_db();
        app
    }

    /// DB を開く前の状態
    fn empty(ctx: egui::Context) -> Self {
        Self {
            db: None,
            db_error: None,
            pdf_fonts: None,
            tab: Tab::Estimates,
            profile: Profile::default(),
            profile_edit: Profile::default(),
            clients: vec![],
            client_edit: Client { honorific: "御中".into(), ..Client::default() },
            client_confirm_delete: false,
            list: vec![],
            editor: None,
            wages: vec![],
            wage_editor: None,
            pending_nav: None,
            allow_close: false,
            ctx,
            status: None,
        }
    }

    fn open_db(&mut self) {
        match Db::open(&default_db_path()) {
            Ok(db) => {
                self.db = Some(db);
                self.db_error = None;
                self.reload_all();
            }
            Err(e) => {
                self.db = None;
                self.db_error = Some(format!("{e:#}"));
            }
        }
    }

    fn ok(&mut self, msg: impl Into<String>) {
        self.status = Some((msg.into(), false));
    }

    fn err(&mut self, e: anyhow::Error) {
        self.status = Some((format!("エラー: {e:#}"), true));
    }

    fn reload_all(&mut self) {
        let Some(db) = self.db.as_mut() else { return };
        let res = (|| -> anyhow::Result<()> {
            self.profile = db.load_profile()?;
            self.profile_edit = self.profile.clone();
            self.clients = db.list_clients()?;
            Ok(())
        })();
        if let Err(e) = res {
            self.err(e);
        }
        self.reload_list();
    }

    fn reload_list(&mut self) {
        if self.tab == Tab::Wages {
            return self.reload_wages();
        }
        let Some(kind) = self.tab.kind() else { return };
        let Some(db) = self.db.as_mut() else { return };
        match db.list_documents(kind) {
            Ok(l) => self.list = l,
            Err(e) => self.err(e),
        }
    }

    fn has_unsaved(&self) -> bool {
        self.editor.as_ref().is_some_and(Editor::dirty) || self.wage_editor.as_ref().is_some_and(WageEditor::dirty)
    }

    /// 編集中の内容が未保存なら確認ダイアログを出し、そうでなければすぐ移動する
    fn request_nav(&mut self, nav: Nav) {
        if self.has_unsaved() {
            self.pending_nav = Some(nav);
        } else {
            self.perform_nav(nav);
        }
    }

    fn perform_nav(&mut self, nav: Nav) {
        self.pending_nav = None;
        match nav {
            Nav::Tab(tab) => self.switch_tab(tab),
            Nav::Open(id) => self.open_document(id),
            Nav::New(kind) => self.new_document(kind),
            Nav::OpenWage(id) => self.open_wage(id),
            Nav::NewWage => self.new_wage(),
            Nav::Quit => {
                self.allow_close = true;
                self.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    fn ui_unsaved_dialog(&mut self, ctx: &egui::Context) {
        let Some(nav) = self.pending_nav else { return };
        let label = match &self.wage_editor {
            Some(_) => "専従者給与",
            None => self.editor.as_ref().map(|e| e.doc.kind.label()).unwrap_or("帳票"),
        };
        let mut choice: Option<u8> = None;
        let resp = egui::Modal::new(egui::Id::unique("unsaved_dialog")).show(ctx, |ui| {
            ui.set_width(360.0);
            ui.heading("保存されていない変更があります");
            ui.add_space(6.0);
            ui.label(format!("編集中の{label}を保存しますか？"));
            ui.add_space(10.0);
            let verb = if matches!(nav, Nav::Quit) { "終了" } else { "移動" };
            ui.horizontal(|ui| {
                if ui.button(format!("保存して{verb}")).clicked() {
                    choice = Some(0);
                }
                if ui.button(format!("保存せずに{verb}")).clicked() {
                    choice = Some(1);
                }
                if ui.button("キャンセル").clicked() {
                    choice = Some(2);
                }
            });
        });
        if choice.is_none() && resp.should_close() {
            choice = Some(2);
        }
        match choice {
            Some(0) => {
                let saved = if self.wage_editor.is_some() { self.save_wage() } else { self.save_current() };
                if saved {
                    self.perform_nav(nav);
                } else {
                    // 保存に失敗したら編集画面に戻す（エラーはステータスに表示済み）
                    self.pending_nav = None;
                }
            }
            Some(1) => self.perform_nav(nav),
            Some(_) => self.pending_nav = None,
            None => {}
        }
    }

    fn switch_tab(&mut self, tab: Tab) {
        if self.tab == tab {
            return;
        }
        self.tab = tab;
        self.editor = None;
        self.wage_editor = None;
        self.reload_list();
    }

    fn open_document(&mut self, id: i32) {
        let Some(db) = self.db.as_mut() else { return };
        match db.load_document(id) {
            Ok(d) => self.editor = Some(Editor::new(d, true)),
            Err(e) => self.err(e),
        }
    }

    fn new_document(&mut self, kind: DocKind) {
        self.editor = Some(Editor::new(Document::new(kind, today(), &self.profile), false));
    }

    /// 入力中の日付文字列を反映。不正なら Err。
    fn commit_editor_fields(&mut self) -> anyhow::Result<()> {
        let Some(ed) = self.editor.as_mut() else { return Ok(()) };
        ed.doc.issue_date =
            parse_date(&ed.issue_text).ok_or_else(|| anyhow::anyhow!("発行日は YYYY-MM-DD 形式で入力してください"))?;
        ed.doc.payment_due = if ed.due_text.trim().is_empty() {
            None
        } else {
            Some(
                parse_date(&ed.due_text)
                    .ok_or_else(|| anyhow::anyhow!("支払期限は YYYY-MM-DD 形式で入力してください"))?,
            )
        };
        Ok(())
    }

    fn save_current(&mut self) -> bool {
        if let Err(e) = self.commit_editor_fields() {
            self.err(e);
            return false;
        }
        let suffix = self.profile.number_suffix.clone();
        let (Some(db), Some(ed)) = (self.db.as_mut(), self.editor.as_mut()) else { return false };
        ed.doc.items.retain(|i| !(i.description.trim().is_empty() && i.unit_price == 0));
        match db.save_document(&mut ed.doc, &suffix) {
            Ok(_) => {
                ed.mark_saved();
                let msg = format!("{} {} を保存しました", ed.doc.kind.label(), ed.doc.doc_number);
                self.ok(msg);
                self.reload_list();
                true
            }
            Err(e) => {
                self.err(e);
                false
            }
        }
    }

    /// PDF 用のフォントを読み込む（初回だけ）。失敗したらエラーを表示して false。
    fn ensure_fonts(&mut self) -> bool {
        if self.pdf_fonts.is_none() {
            match Fonts::load_system() {
                Ok(f) => self.pdf_fonts = Some(f),
                Err(e) => self.err(e),
            }
        }
        self.pdf_fonts.is_some()
    }

    fn export_pdf(&mut self) {
        if !self.save_current() || !self.ensure_fonts() {
            return;
        }
        let (Some(ed), Some(fonts)) = (self.editor.as_ref(), self.pdf_fonts.as_ref()) else { return };
        let bytes = match pdf::render(&ed.doc, &self.profile, fonts) {
            Ok(b) => b,
            Err(e) => return self.err(e),
        };
        let name = pdf::default_file_name(&ed.doc, &self.profile);
        self.save_pdf(&name, &bytes);
    }

    /// 保存先を選んで PDF を書き出し、開く
    fn save_pdf(&mut self, name: &str, bytes: &[u8]) {
        let mut dialog = rfd::FileDialog::new().add_filter("PDF", &["pdf"]).set_file_name(name);
        // 前回の出力先（なければ「書類」フォルダ）から開く
        let last_dir = self
            .db
            .as_ref()
            .and_then(|db| db.get_setting(SETTING_PDF_DIR).ok().flatten())
            .map(std::path::PathBuf::from)
            .filter(|d| d.is_dir());
        if let Some(dir) = last_dir.or_else(documents_dir) {
            dialog = dialog.set_directory(dir);
        }
        let Some(path) = dialog.save_file() else { return };
        match std::fs::write(&path, bytes) {
            Ok(()) => {
                let _ = std::process::Command::new("open").arg(&path).spawn();
                if let (Some(db), Some(dir)) = (self.db.as_ref(), path.parent().and_then(|d| d.to_str())) {
                    // 覚えられなくても出力自体は成功しているので、失敗は無視する
                    let _ = db.set_setting(SETTING_PDF_DIR, dir);
                }
                self.ok(format!("PDF を出力しました: {}", path.display()));
            }
            Err(e) => self.err(e.into()),
        }
    }

    /// すべてのデータを 1 ファイルに書き出す（保存先はダイアログで選ぶ）
    fn backup(&mut self) {
        let Some(db) = self.db.as_ref() else { return };
        let name = format!("見積書請求書_backup_{}.sqlite3", Local::now().format("%Y%m%d_%H%M"));
        let mut dialog = rfd::FileDialog::new().add_filter("SQLite", &["sqlite3"]).set_file_name(name);
        if let Some(dir) = documents_dir() {
            dialog = dialog.set_directory(dir);
        }
        let Some(path) = dialog.save_file() else { return };
        match db.backup_to(&path) {
            Ok(()) => self.ok(format!("バックアップを保存しました: {}", path.display())),
            Err(e) => self.err(e),
        }
    }

    fn make_invoice_from_estimate(&mut self) {
        if !self.save_current() {
            return;
        }
        let Some(ed) = self.editor.as_ref() else { return };
        let mut inv = ed.doc.to_invoice(today(), &self.profile);
        inv.fill_blank_order_number(&self.clients);
        self.tab = Tab::Invoices;
        self.reload_list();
        self.editor = Some(Editor::new(inv, false));
        self.ok("見積書から請求書を作成しました。不要な明細を削除して保存してください");
    }

    fn duplicate_current(&mut self) {
        let Some(ed) = self.editor.as_ref() else { return };
        let mut d = ed.doc.duplicate(today());
        d.fill_blank_order_number(&self.clients);
        self.editor = Some(Editor::new(d, false));
        self.ok("複製しました（未保存）");
    }

    fn delete_current(&mut self) {
        let Some(id) = self.editor.as_ref().and_then(|e| e.doc.id) else {
            self.editor = None;
            return;
        };
        let Some(db) = self.db.as_mut() else { return };
        match db.delete_document(id) {
            Ok(()) => {
                self.editor = None;
                self.ok("削除しました");
                self.reload_list();
            }
            Err(e) => self.err(e),
        }
    }

    // ------------------------------------------------------------ views

    fn ui_tabs(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            for (tab, label) in [
                (Tab::Estimates, "見積書"),
                (Tab::Invoices, "請求書"),
                (Tab::Wages, "専従者給与"),
                (Tab::Clients, "取引先"),
                (Tab::Profile, "発行者設定"),
            ] {
                if ui.selectable_label(self.tab == tab, RichText::new(label).size(16.0)).clicked() && self.tab != tab {
                    self.request_nav(Nav::Tab(tab));
                }
            }
            ui.separator();
            if let Some((msg, is_err)) = &self.status {
                let color = if *is_err { Color32::from_rgb(200, 40, 40) } else { Color32::from_rgb(30, 130, 60) };
                ui.colored_label(color, msg);
            }
        });
    }

    fn ui_doc_list(&mut self, ui: &mut egui::Ui, kind: DocKind) {
        ui.horizontal(|ui| {
            ui.heading(format!("{}一覧", kind.label()));
            if ui.button("＋ 新規作成").clicked() {
                self.request_nav(Nav::New(kind));
            }
        });
        ui.separator();
        let selected = self.editor.as_ref().and_then(|e| e.doc.id);
        let mut open: Option<i32> = None;
        egui::ScrollArea::vertical().show(ui, |ui| {
            for s in &self.list {
                let text = format!(
                    "{}  {}\n{}\n{}  {}",
                    s.issue_date.format("%Y/%m/%d"),
                    s.doc_number,
                    s.client_name,
                    s.title,
                    yen(s.total)
                );
                if ui.selectable_label(selected == Some(s.id), text).clicked() {
                    open = Some(s.id);
                }
                ui.separator();
            }
            if self.list.is_empty() {
                ui.label("まだありません。「＋ 新規作成」から作成してください。");
            }
        });
        if let Some(id) = open.filter(|&id| selected != Some(id)) {
            self.request_nav(Nav::Open(id));
        }
    }

    fn ui_editor(&mut self, ui: &mut egui::Ui) {
        let Some(ed) = self.editor.as_mut() else {
            ui.centered_and_justified(|ui| ui.label("左の一覧から選択するか、新規作成してください"));
            return;
        };
        let clients = self.clients.clone();
        let overtime_rate = self.profile.overtime_rate;
        let mut action: Option<&'static str> = None;

        egui::ScrollArea::vertical().show(ui, |ui| {
            let kind = ed.doc.kind;
            ui.horizontal(|ui| {
                let title = if ed.doc.id.is_some() {
                    format!("{} {}", kind.label(), ed.doc.doc_number)
                } else {
                    format!("{}（新規）", kind.label())
                };
                ui.heading(title);
                if !ed.persisted || ed.dirty() {
                    ui.colored_label(Color32::from_rgb(200, 120, 0), "● 未保存");
                }
            });
            ui.add_space(6.0);

            egui::Grid::new("doc_header").num_columns(4).spacing([12.0, 6.0]).show(ui, |ui| {
                ui.label(format!("{}番号", if kind == DocKind::Estimate { "見積" } else { "請求" }));
                ui.add(text_field(&mut ed.doc.doc_number, 220.0).hint_text("空欄なら自動採番"));
                ui.label("発行日");
                ui.add(text_field(&mut ed.issue_text, 120.0).hint_text("YYYY-MM-DD"));
                ui.end_row();

                ui.label("取引先");
                let current = ed.doc.client_id.and_then(|id| clients.iter().find(|c| c.id == Some(id)));
                let mut picked: Option<Client> = None;
                egui::ComboBox::from_id_salt("client_pick")
                    .selected_text(current.map(|c| c.name.clone()).unwrap_or_else(|| "（選択して宛先に反映）".into()))
                    .width(220.0)
                    .show_ui(ui, |ui| {
                        for c in &clients {
                            if ui.selectable_label(current.map(|x| x.id) == Some(c.id), &c.name).clicked() {
                                picked = Some(c.clone());
                            }
                        }
                    });
                if let Some(c) = picked {
                    ed.doc.apply_client(&c);
                }
                match kind {
                    DocKind::Estimate => {
                        ui.label("有効期限");
                        ui.add(text_field(&mut ed.doc.valid_period, 160.0));
                    }
                    DocKind::Invoice => {
                        ui.label("支払期限");
                        ui.add(text_field(&mut ed.due_text, 120.0).hint_text("YYYY-MM-DD"));
                    }
                }
                ui.end_row();

                ui.label("宛名");
                ui.add(text_field(&mut ed.doc.client_name, 220.0));
                ui.label("敬称");
                ui.add(text_field(&mut ed.doc.client_honorific, 60.0));
                ui.end_row();

                ui.label("〒");
                ui.add(text_field(&mut ed.doc.client_postal_code, 120.0));
                if kind == DocKind::Invoice {
                    ui.label("件名");
                    ui.add(text_field(&mut ed.doc.subject, 300.0).hint_text("{年}年{月}月分業務委託作業請求書"))
                        .on_hover_text(PLACEHOLDER_HELP);
                    // 注文番号を件名のすぐ下に置く
                    ui.end_row();
                    ui.label("");
                    ui.label("");
                }
                ui.label("注文番号");
                ui.add(text_field(&mut ed.doc.order_number, 300.0).hint_text("取引先の発注番号（空欄なら印字しない）"));
                ui.end_row();

                ui.label("住所1");
                ui.add(text_field(&mut ed.doc.client_address1, 300.0));
                ui.label("住所2");
                ui.add(text_field(&mut ed.doc.client_address2, 300.0));
                ui.end_row();
            });

            // 差し込みを使っているときは、発行日で置き換えた結果を見せる
            let issue = parse_date(&ed.issue_text).unwrap_or(ed.doc.issue_date);
            if kind == DocKind::Invoice && ed.doc.subject.contains('{') {
                ui.label(
                    RichText::new(format!("件名の表示: {}", fill_date_placeholders(&ed.doc.subject, issue))).weak(),
                );
            }

            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("明細").strong());
                ui.label(RichText::new("（件名・品名の差し込み: {年} {月} など）").weak().small())
                    .on_hover_text(PLACEHOLDER_HELP);
            });
            items_table(ui, &mut ed.doc.items, overtime_rate);

            ui.add_space(8.0);
            let t = ed.doc.totals();
            egui::Grid::new("totals").num_columns(2).spacing([24.0, 2.0]).show(ui, |ui| {
                ui.label("10%対象（税抜）");
                ui.label(format!("{}  （税 {}）", yen(t.subtotal_10), yen(t.tax_10)));
                ui.end_row();
                if t.subtotal_8 > 0 {
                    ui.label("8%対象（税抜）");
                    ui.label(format!("{}  （税 {}）", yen(t.subtotal_8), yen(t.tax_8)));
                    ui.end_row();
                }
                ui.label("小計");
                ui.label(yen(t.subtotal()));
                ui.end_row();
                ui.label("消費税");
                ui.label(yen(t.tax()));
                ui.end_row();
                ui.label(RichText::new("合計（税込）").strong());
                ui.label(RichText::new(yen(t.total())).strong().size(18.0));
                ui.end_row();
            });

            ui.add_space(8.0);
            ui.label(RichText::new("備考").strong());
            ui.add(egui::TextEdit::multiline(&mut ed.doc.notes).desired_rows(6).desired_width(f32::INFINITY));

            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.button(RichText::new("💾 保存").size(15.0)).clicked() {
                    action = Some("save");
                }
                if ui.button(RichText::new("📄 PDF 出力").size(15.0)).clicked() {
                    action = Some("pdf");
                }
                if kind == DocKind::Estimate && ui.button("➡ 請求書を作成").clicked() {
                    action = Some("invoice");
                }
                if ui.button("複製").clicked() {
                    action = Some("dup");
                }
                ui.separator();
                if ed.confirm_delete {
                    ui.colored_label(Color32::from_rgb(200, 40, 40), "本当に削除しますか？");
                    if ui.button("削除する").clicked() {
                        action = Some("delete");
                    }
                    if ui.button("キャンセル").clicked() {
                        ed.confirm_delete = false;
                    }
                } else if ui.button("削除").clicked() {
                    ed.confirm_delete = true;
                }
            });
        });

        match action {
            Some("save") => {
                self.save_current();
            }
            Some("pdf") => self.export_pdf(),
            Some("invoice") => self.make_invoice_from_estimate(),
            Some("dup") => self.duplicate_current(),
            Some("delete") => self.delete_current(),
            _ => {}
        }
    }

    fn ui_clients(&mut self, ui: &mut egui::Ui) {
        let mut select: Option<Client> = None;
        egui::Panel::left("client_list").default_size(300.0).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading("取引先");
                if ui.button("＋ 新規").clicked() {
                    select = Some(Client { honorific: "御中".into(), ..Client::default() });
                }
            });
            ui.separator();
            egui::ScrollArea::vertical().show(ui, |ui| {
                for c in &self.clients {
                    if ui.selectable_label(self.client_edit.id == c.id, &c.name).clicked() {
                        select = Some(c.clone());
                    }
                }
            });
        });
        if let Some(c) = select {
            self.client_edit = c;
            self.client_confirm_delete = false;
        }

        let mut action: Option<&'static str> = None;
        egui::CentralPanel::default().show(ui, |ui| {
            let c = &mut self.client_edit;
            ui.heading(if c.id.is_some() { "取引先の編集" } else { "取引先の新規登録" });
            ui.add_space(6.0);
            egui::Grid::new("client_form").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                ui.label("名称");
                ui.add(egui::TextEdit::singleline(&mut c.name).hint_text("株式会社〇〇").desired_width(320.0));
                ui.end_row();
                ui.label("敬称");
                ui.add(egui::TextEdit::singleline(&mut c.honorific).desired_width(80.0));
                ui.end_row();
                ui.label("〒");
                ui.add(egui::TextEdit::singleline(&mut c.postal_code).desired_width(120.0));
                ui.end_row();
                ui.label("住所1");
                ui.add(egui::TextEdit::singleline(&mut c.address1).desired_width(320.0));
                ui.end_row();
                ui.label("住所2（建物名等）");
                ui.add(egui::TextEdit::singleline(&mut c.address2).desired_width(320.0));
                ui.end_row();
                ui.label("既定の注文番号");
                ui.add(
                    egui::TextEdit::singleline(&mut c.default_order_number)
                        .hint_text("帳票でこの取引先を選ぶと入力される")
                        .desired_width(320.0),
                );
                ui.end_row();
            });
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.button("💾 保存").clicked() {
                    action = Some("save");
                }
                if c.id.is_some() {
                    if self.client_confirm_delete {
                        if ui.button("本当に削除する").clicked() {
                            action = Some("delete");
                        }
                        if ui.button("キャンセル").clicked() {
                            self.client_confirm_delete = false;
                        }
                    } else if ui.button("削除").clicked() {
                        self.client_confirm_delete = true;
                    }
                }
            });
        });

        let Some(db) = self.db.as_mut() else { return };
        match action {
            Some("save") => {
                if self.client_edit.name.trim().is_empty() {
                    self.status = Some(("名称を入力してください".into(), true));
                    return;
                }
                match db.save_client(&self.client_edit) {
                    Ok(id) => {
                        self.client_edit.id = Some(id);
                        self.ok("取引先を保存しました");
                        self.reload_all();
                    }
                    Err(e) => self.err(e),
                }
            }
            Some("delete") => {
                if let Some(id) = self.client_edit.id {
                    match db.delete_client(id) {
                        Ok(()) => {
                            self.client_edit = Client { honorific: "御中".into(), ..Client::default() };
                            self.client_confirm_delete = false;
                            self.ok("取引先を削除しました（作成済みの帳票の宛先は残ります）");
                            self.reload_all();
                        }
                        Err(e) => self.err(e),
                    }
                }
            }
            _ => {}
        }
    }

    fn ui_profile(&mut self, ui: &mut egui::Ui) {
        let mut save = false;
        let mut backup = false;
        egui::ScrollArea::vertical().show(ui, |ui| {
            let p = &mut self.profile_edit;
            ui.heading("発行者設定（帳票の差出人）");
            ui.add_space(6.0);
            egui::Grid::new("profile_form").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                ui.label("氏名・社名");
                ui.add(egui::TextEdit::singleline(&mut p.name).hint_text("山田　太郎").desired_width(320.0));
                ui.end_row();
                ui.label("印影の文字");
                ui.add(
                    egui::TextEdit::singleline(&mut p.seal_text)
                        .hint_text("山田（空欄なら印影なし）")
                        .desired_width(120.0),
                );
                ui.end_row();
                ui.label("〒");
                ui.add(egui::TextEdit::singleline(&mut p.postal_code).desired_width(120.0));
                ui.end_row();
                ui.label("住所1");
                ui.add(egui::TextEdit::singleline(&mut p.address1).desired_width(320.0));
                ui.end_row();
                ui.label("住所2");
                ui.add(egui::TextEdit::singleline(&mut p.address2).desired_width(320.0));
                ui.end_row();
                ui.label("登録番号（インボイス）");
                ui.add(
                    egui::TextEdit::singleline(&mut p.registration_number)
                        .hint_text("T1234567890123")
                        .desired_width(200.0),
                );
                ui.end_row();
                ui.label("TEL");
                ui.add(egui::TextEdit::singleline(&mut p.tel).desired_width(200.0));
                ui.end_row();
                ui.label("振込先（請求書）");
                ui.add(egui::TextEdit::multiline(&mut p.bank_info).desired_rows(3).desired_width(320.0));
                ui.end_row();
                ui.label("番号の記号");
                ui.add(
                    egui::TextEdit::singleline(&mut p.number_suffix)
                        .hint_text("Y → EST-20260918-Y1")
                        .desired_width(80.0),
                );
                ui.end_row();
                ui.label("超過・控除の単価（円/h）");
                ui.add(egui::DragValue::new(&mut p.overtime_rate).speed(100.0).range(0..=1_000_000).prefix("¥ "));
                ui.end_row();
            });
            ui.add_space(8.0);
            ui.label(RichText::new("請求書 件名の初期値").strong());
            ui.add(
                egui::TextEdit::singleline(&mut p.invoice_subject)
                    .hint_text("{年}年{月}月分業務委託作業請求書")
                    .desired_width(f32::INFINITY),
            );
            ui.label(RichText::new(PLACEHOLDER_HELP).weak().small());
            ui.label(RichText::new("見積書 備考の初期値").strong());
            ui.add(egui::TextEdit::multiline(&mut p.estimate_notes).desired_rows(6).desired_width(f32::INFINITY));
            ui.label(RichText::new("請求書 備考の初期値").strong());
            ui.add(egui::TextEdit::multiline(&mut p.invoice_notes).desired_rows(4).desired_width(f32::INFINITY));
            ui.add_space(10.0);
            if ui.button(RichText::new("💾 保存").size(15.0)).clicked() {
                save = true;
            }

            ui.add_space(16.0);
            ui.separator();
            ui.label(RichText::new("データ").strong());
            ui.label(format!("保存場所: {}", default_db_path().display()));
            if ui.button("バックアップを保存…").on_hover_text("すべてのデータを 1 つのファイルに書き出します").clicked()
            {
                backup = true;
            }
        });
        if backup {
            self.backup();
        }
        if save {
            let Some(db) = self.db.as_mut() else { return };
            match db.save_profile(&self.profile_edit) {
                Ok(()) => {
                    self.profile = self.profile_edit.clone();
                    self.ok("発行者設定を保存しました");
                }
                Err(e) => self.err(e),
            }
        }
    }

    fn ui_db_error(&mut self, ui: &mut egui::Ui) {
        egui::CentralPanel::default().show(ui, |ui| {
            ui.heading("データファイルを開けません");
            ui.add_space(8.0);
            if let Some(e) = &self.db_error {
                ui.colored_label(Color32::from_rgb(200, 40, 40), e);
            }
            ui.add_space(8.0);
            ui.label(format!("保存場所: {}", default_db_path().display()));
            ui.label(format!(
                "フォルダの書き込み権限を確認してください。別の場所を使うときは環境変数 {DB_PATH_ENV} で指定できます。"
            ));
            ui.add_space(8.0);
            if ui.button("もう一度開く").clicked() {
                self.open_db();
            }
        });
    }
}

/// 明細テーブル（行の追加・削除・並べ替え）
fn items_table(ui: &mut egui::Ui, items: &mut Vec<Item>, overtime_rate: i64) {
    let mut remove: Option<usize> = None;
    let mut swap: Option<(usize, usize)> = None;
    let n = items.len();
    egui::Grid::new("items").num_columns(8).striped(true).spacing([8.0, 4.0]).show(ui, |ui| {
        for h in ["内容", "数量", "単位", "単価(税抜)", "税率", "金額(税抜)", "", ""] {
            ui.label(RichText::new(h).strong());
        }
        ui.end_row();
        for (i, it) in items.iter_mut().enumerate() {
            ui.push_id(i, |ui| {
                ui.add(text_field(&mut it.description, 320.0).hint_text("業務委託料（2026年11月分）"));
            });
            ui.add(egui::DragValue::new(&mut it.quantity).speed(0.25).range(0.0..=100_000.0).max_decimals(2));
            ui.push_id(("unit", i), |ui| {
                ui.add(egui::TextEdit::singleline(&mut it.unit).desired_width(40.0));
            });
            ui.add(
                egui::DragValue::new(&mut it.unit_price)
                    .speed(100.0)
                    .range(-1_000_000_000..=1_000_000_000)
                    .prefix("¥ ")
                    .custom_formatter(|v, _| comma(v as i64))
                    .custom_parser(|s| s.replace([',', '¥', ' '], "").parse::<f64>().ok()),
            );
            egui::ComboBox::from_id_salt(("rate", i))
                .selected_text(if it.tax_rate == 8 { "8%※" } else { "10%" })
                .width(60.0)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut it.tax_rate, 10, "10%");
                    ui.selectable_value(&mut it.tax_rate, 8, "8%（軽減）");
                });
            ui.label(yen(it.amount()));
            ui.horizontal(|ui| {
                if ui.add_enabled(i > 0, egui::Button::new("↑")).clicked() {
                    swap = Some((i, i - 1));
                }
                if ui.add_enabled(i + 1 < n, egui::Button::new("↓")).clicked() {
                    swap = Some((i, i + 1));
                }
            });
            if ui.button("✕").on_hover_text("行を削除").clicked() {
                remove = Some(i);
            }
            ui.end_row();
        }
    });
    if let Some((a, b)) = swap {
        items.swap(a, b);
    }
    if let Some(i) = remove {
        items.remove(i);
    }
    ui.horizontal(|ui| {
        if ui.button("＋ 行を追加").clicked() {
            items.push(Item::default());
        }
        if ui.button("＋ 超過/控除精算行").on_hover_text("時間精算の行（h × 単価）を追加").clicked()
        {
            items.push(Item {
                description: "超過精算".into(),
                quantity: 0.0,
                unit: "h".into(),
                unit_price: overtime_rate,
                tax_rate: 10,
            });
        }
    });
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if self.db.is_none() {
            self.ui_db_error(ui);
            return;
        }
        egui::Panel::top("tabs").show(ui, |ui| {
            ui.add_space(4.0);
            self.ui_tabs(ui);
            ui.add_space(4.0);
        });
        match self.tab {
            Tab::Estimates | Tab::Invoices => {
                let kind = self.tab.kind().unwrap();
                egui::Panel::left("doc_list").default_size(320.0).show(ui, |ui| self.ui_doc_list(ui, kind));
                egui::CentralPanel::default().show(ui, |ui| self.ui_editor(ui));
            }
            Tab::Wages => {
                egui::Panel::left("wage_list").default_size(280.0).show(ui, |ui| self.ui_wage_list(ui));
                egui::CentralPanel::default().show(ui, |ui| self.ui_wage_editor(ui));
            }
            Tab::Clients => self.ui_clients(ui),
            Tab::Profile => {
                egui::CentralPanel::default().show(ui, |ui| self.ui_profile(ui));
            }
        }

        // ウィンドウを閉じる（⌘Q 含む）ときも未保存なら確認する
        let ctx = ui.ctx().clone();
        if ctx.input(|i| i.viewport().close_requested()) && !self.allow_close && self.has_unsaved() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.pending_nav = Some(Nav::Quit);
        }
        self.ui_unsaved_dialog(&ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draw(ctx: &egui::Context, app: &mut App) {
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| match app.tab {
            Tab::Clients => app.ui_clients(ui),
            _ => app.ui_editor(ui),
        });
        out.textures_delta.clear(); // 画面がないので描画データは捨てる
    }

    #[test]
    fn order_number_is_edited_saved_and_inherited_without_a_window() {
        let ctx = egui::Context::default();
        let mut app = App::empty(ctx.clone());
        app.db = Some(Db::open_in_memory().unwrap());
        app.client_edit.name = "株式会社サンプル".into();
        app.client_edit.default_order_number = "PO-SAMPLE-001".into();
        app.db.as_mut().unwrap().save_client(&app.client_edit).unwrap();
        app.reload_all();
        app.tab = Tab::Clients;
        draw(&ctx, &mut app);

        app.tab = Tab::Estimates;
        app.new_document(DocKind::Estimate);
        let client = app.clients[0].clone();
        app.editor.as_mut().unwrap().doc.apply_client(&client);
        draw(&ctx, &mut app);
        assert!(app.save_current());
        assert!(!app.has_unsaved());

        // 注文番号だけの変更も未保存として扱う
        app.editor.as_mut().unwrap().doc.order_number = "PO-SAMPLE-002".into();
        assert!(app.has_unsaved());

        // 見積書 → 請求書 → 複製で引き継ぐ
        app.make_invoice_from_estimate();
        draw(&ctx, &mut app);
        let doc = &app.editor.as_ref().unwrap().doc;
        assert_eq!((doc.kind, doc.order_number.as_str()), (DocKind::Invoice, "PO-SAMPLE-002"));
        assert!(app.save_current());
        app.duplicate_current();
        let doc = &app.editor.as_ref().unwrap().doc;
        assert_eq!((doc.id, doc.order_number.as_str()), (None, "PO-SAMPLE-002"));
    }

    #[test]
    fn blank_order_number_is_filled_on_duplicate_and_invoice_creation() {
        // (取引先の既定値, 元の帳票の注文番号, 引き継ぎ先の注文番号)
        for (default, source, expected) in
            [("PO-SAMPLE-001", "", "PO-SAMPLE-001"), ("PO-SAMPLE-001", "PO-SAMPLE-002", "PO-SAMPLE-002"), ("", "", "")]
        {
            let mut app = App::empty(egui::Context::default());
            app.db = Some(Db::open_in_memory().unwrap());
            app.client_edit.name = "株式会社サンプル".into();
            app.client_edit.default_order_number = default.into();
            app.db.as_mut().unwrap().save_client(&app.client_edit).unwrap();
            app.reload_all();
            app.new_document(DocKind::Estimate);
            let client = app.clients[0].clone();
            let doc = &mut app.editor.as_mut().unwrap().doc;
            doc.apply_client(&client);
            doc.order_number = source.into();
            assert!(app.save_current());
            let id = app.editor.as_ref().unwrap().doc.id.unwrap();

            app.duplicate_current();
            assert_eq!(app.editor.as_ref().unwrap().doc.order_number, expected);

            app.open_document(id);
            app.make_invoice_from_estimate();
            let doc = &app.editor.as_ref().unwrap().doc;
            assert_eq!((doc.kind, doc.order_number.as_str()), (DocKind::Invoice, expected));

            // 元の帳票は変わらない
            assert_eq!(app.db.as_mut().unwrap().load_document(id).unwrap().order_number, source);
        }
    }
}
