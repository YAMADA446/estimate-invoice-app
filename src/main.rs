mod app;
mod db;
mod model;
mod payroll;
mod payroll_pdf;
mod pdf;

use std::sync::Arc;

use eframe::egui;

/// macOS のヒラギノを UI フォントとして登録（日本語表示のため）
pub fn setup_ui_fonts(ctx: &egui::Context) {
    let candidates = [
        "/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc",
        "/System/Library/Fonts/Hiragino Sans GB.ttc",
        "/Library/Fonts/Arial Unicode.ttf",
    ];
    let Some(bytes) = candidates.iter().find_map(|p| std::fs::read(p).ok()) else {
        eprintln!("日本語フォントが見つかりませんでした");
        return;
    };
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert("jp".into(), Arc::new(egui::FontData::from_owned(bytes)));
    for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
        fonts.families.entry(family).or_default().insert(0, "jp".into());
    }
    ctx.set_fonts(fonts);
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    // 動作確認用: ダミーデータでサンプル PDF を書き出す（DB 不要）
    if let Some(pos) = args.iter().position(|a| a == "--render-samples") {
        let dir = args.get(pos + 1).map(String::as_str).unwrap_or(".");
        return render_samples(dir);
    }
    // データファイルの場所を表示する（make db-shell 用）
    if args.iter().any(|a| a == "--db-path") {
        println!("{}", db::default_db_path().display());
        return Ok(());
    }
    // SQL ファイルをデータファイルに投入する（make seed-local 用）。スキーマは開くときに適用される
    if let Some(pos) = args.iter().position(|a| a == "--seed") {
        let file = args.get(pos + 1).ok_or_else(|| anyhow::anyhow!("--seed には SQL ファイルを指定してください"))?;
        let path = db::default_db_path();
        let mut db = db::Db::open(&path)?;
        db.execute_sql_file(std::path::Path::new(file))?;
        println!("{} を {} に投入しました", file, path.display());
        return Ok(());
    }

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("見積書・請求書")
            .with_inner_size([1360.0, 900.0])
            .with_min_inner_size([960.0, 640.0]),
        ..Default::default()
    };
    eframe::run_native("見積書・請求書", options, Box::new(|cc| Ok(Box::new(app::App::new(cc)))))
        .map_err(|e| anyhow::anyhow!("{e}"))
}

fn render_samples(dir: &str) -> anyhow::Result<()> {
    use chrono::NaiveDate;
    use model::{DocKind, Document, Item, Profile};

    let profile = Profile {
        name: "見本　太郎".into(),
        postal_code: "100-0001".into(),
        address1: "東京都千代田区千代田一丁目1番1号".into(),
        address2: "サンプルビル101号".into(),
        registration_number: "T0000000000000".into(),
        tel: "090-0000-0000".into(),
        bank_info: "サンプル銀行本店\n普通0000000 ﾐﾎﾝﾀﾛｳ".into(),
        seal_text: "見本".into(),
        number_suffix: "Y".into(),
        overtime_rate: 3_000,
        estimate_notes: "「※」は軽減税率対象品目です\n・業務内容：システム開発支援\n・委託期間：2026年11月1日 〜 2026年12月31日\n・精算条件：140h 〜 180h/月（超過・控除単価：￥3,000/h）\n・支払条件：月末締め翌月末日払い（振込手数料は貴社負担）".into(),
        invoice_subject: "{年}年{月}月分業務委託作業請求書".into(),
        invoice_notes: "お支払い期日が金融機関休業日の場合は、その翌営業日をお振込み期日とさせて頂きます。\n本書受領後7日以内に諾否のご連絡をお願いします。".into(),
    };
    let d = |y, m, day| NaiveDate::from_ymd_opt(y, m, day).unwrap();
    let mut est = Document::new(DocKind::Estimate, d(2026, 9, 18), &profile);
    est.doc_number = "EST-20260918-Y1".into();
    est.client_name = "株式会社サンプル".into();
    est.client_postal_code = "123-4567".into();
    est.client_address1 = "東京都サンプル区見本町一丁目2番3号".into();
    est.client_address2 = "サンプルタワー20F".into();
    est.items = vec![
        Item { description: "業務委託料（2026年11月分）".into(), unit_price: 500_000, ..Item::default() },
        Item { description: "業務委託料（2026年12月分）".into(), unit_price: 500_000, ..Item::default() },
    ];
    let mut inv = est.to_invoice(d(2026, 10, 30), &profile);
    inv.doc_number = "INV-20261030-Y1".into();
    inv.items = vec![
        Item {
            description: "業務委託料（{年}年{月}月分）基本：140-180h".into(),
            unit: "ヶ月".into(),
            unit_price: 500_000,
            ..Item::default()
        },
        Item {
            description: "超過精算（185.5h − 180h）".into(),
            quantity: 5.5,
            unit: "h".into(),
            unit_price: 3_000,
            tax_rate: 10,
        },
    ];

    let fonts = pdf::Fonts::load_system()?;
    std::fs::create_dir_all(dir)?;
    // 注文番号あり（上の 2 件は注文番号なし）
    let with_order_number = |doc: &Document, number: &str| Document {
        doc_number: number.into(),
        order_number: "PO-SAMPLE-001".into(),
        ..doc.clone()
    };
    let est_ordered = with_order_number(&est, "EST-20260918-Y2");
    let inv_ordered = with_order_number(&inv, "INV-20261030-Y2");
    for doc in [&est, &inv, &est_ordered, &inv_ordered] {
        let path = std::path::Path::new(dir).join(pdf::default_file_name(doc, &profile));
        std::fs::write(&path, pdf::render(doc, &profile, &fonts)?)?;
        println!("{}", path.display());
    }

    // 専従者給与（毎月の税額 0 円の例と、すべての欄を使う例）
    let mut simple = payroll::WageRecord {
        name: "見本　花子".into(),
        kana: "ミホン　ハナコ".into(),
        address: "東京都千代田区千代田一丁目1番1号サンプルビル101号".into(),
        birth_date: NaiveDate::from_ymd_opt(1980, 4, 1),
        job_title: "事務".into(),
        ..payroll::WageRecord::default()
    };
    for (i, p) in simple.salaries.iter_mut().enumerate() {
        p.pay_date = NaiveDate::from_ymd_opt(payroll::YEAR, i as u32 + 1, 25);
        p.amount = 80_000;
    }
    let mut full = simple.clone();
    full.name = "見本　次郎".into();
    full.kana = "ミホン　ジロウ".into();
    for p in &mut full.salaries {
        p.amount = 800_000;
        p.social_insurance = 10_000;
        p.tax = 70_000;
    }
    full.salaries[0] = payroll::Payment::default();
    full.hire_date = NaiveDate::from_ymd_opt(payroll::YEAR, 2, 1);
    full.bonuses = vec![payroll::Payment {
        pay_date: NaiveDate::from_ymd_opt(payroll::YEAR, 12, 10),
        amount: 500_000,
        social_insurance: 5_000,
        tax: 30_000,
    }];
    full.declared_social_insurance = 203_760;
    full.national_pension = 203_760;
    full.mutual_aid = 276_000;
    full.life_new = 50_000;
    full.life_old = 60_000;
    full.medical_care = 40_000;
    full.pension_new = 30_000;
    full.pension_old = 90_000;
    full.earthquake = 20_000;
    full.old_long_term = 15_000;
    full.disability = payroll::Disability::Special;
    full.remarks = "摘要のサンプル".into();
    let numbers = payroll::MyNumbers {
        payer: payroll::parse_my_number("123456789018")?,
        recipient: payroll::parse_my_number("123456789018")?,
    };
    for (w, numbers) in [(&simple, &payroll::MyNumbers::default()), (&full, &numbers)] {
        for (name, bytes) in [
            (payroll_pdf::slip_file_name(w), payroll_pdf::render_slips(w, &profile, numbers, &fonts)?),
            (payroll_pdf::ledger_file_name(w), payroll_pdf::render_ledger(w, &profile, &fonts)?),
        ] {
            let path = std::path::Path::new(dir).join(name);
            std::fs::write(&path, bytes)?;
            println!("{}", path.display());
        }
    }
    Ok(())
}
