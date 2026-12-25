//! Workbooks that were changed after they were exported, and read back.
mod common;

use std::io::{Cursor, Read, Write};

use calamine::{Reader, Xlsx, open_workbook_from_rs};
use tieout_engine::{CellId, State};
use tieout_models::{Audit, Case, CompanyModel, Options, Party, Refusal, Returned, Taken};

fn full(t: &str) -> CompanyModel {
    let party = |t: &str| Party::from_model(&common::build(t, 80.0));
    common::build_with(t, 93.59, &Options { peers: vec![party("NUE"), party("HD")], target: Some(party("DAL")), ..Default::default() })
}

/// What a person puts in a cell.
#[derive(Clone, Copy)]
enum Put<'a> {
    Number(f64),
    Words(&'a str),
    Nothing,
    /// A formula and what it shows.
    Formula(&'a str, f64),
    /// Leaves the formula and changes what it shows.
    Shows(&'a str),
    Raw(&'a str),
}

/// The file with some cells changed and nothing recalculated, which only a spreadsheet can do.
fn typed(bytes: &[u8], cells: &[(&str, Put)]) -> Vec<u8> {
    let names = open_workbook_from_rs::<Xlsx<_>, _>(Cursor::new(bytes)).unwrap().sheet_names();
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut out = zip::ZipWriter::new(Cursor::new(vec![]));
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).unwrap();
        let name = f.name().unwrap().into_owned();
        let mut text = vec![];
        f.read_to_end(&mut text).unwrap();
        for (place, put) in cells {
            let (tab, cell) = place.split_once('!').unwrap();
            let sheet = names.iter().position(|n| n == tab).unwrap_or_else(|| panic!("no {tab}")) + 1;
            if name != format!("xl/worksheets/sheet{sheet}.xml") {
                continue;
            }
            let mut xml = String::from_utf8(text).unwrap();
            if let Some(start) = xml.find(&format!("<c r=\"{cell}\"")) {
                let end = start + xml[start..].find("</c>").unwrap() + 4;
                let old = xml[start..end].to_string();
                let style = old.split("s=\"").nth(1).map_or(String::new(), |s| format!(" s=\"{}\"", s.split('"').next().unwrap()));
                let new = match put {
                    Put::Number(x) => format!("<c r=\"{cell}\"{style}><v>{x:?}</v></c>"),
                    Put::Words(t) => format!("<c r=\"{cell}\"{style} t=\"inlineStr\"><is><t>{t}</t></is></c>"),
                    Put::Nothing => format!("<c r=\"{cell}\"{style}/>"),
                    Put::Formula(f, x) => format!("<c r=\"{cell}\"{style}><f>{f}</f><v>{x:?}</v></c>"),
                    Put::Shows(t) => {
                        let (a, b) = (old.find("<v>").unwrap() + 3, old.find("</v>").unwrap());
                        let kind = if t.starts_with('#') { " t=\"e\"" } else if t.parse::<f64>().is_ok() { "" } else { " t=\"str\"" };
                        let f = &old[old.find("<f>").unwrap()..a];
                        format!("<c r=\"{cell}\"{style}{kind}>{f}{t}{}", &old[b..])
                    }
                    Put::Raw(inside) => format!("<c r=\"{cell}\"{style}>{inside}</c>"),
                };
                xml.replace_range(start..end, &new);
            } else {
                // An empty cell, at the end of its row.
                let Put::Words(t) = put else { panic!("{place} is empty") };
                let row = cell.trim_start_matches(|c: char| c.is_ascii_alphabetic());
                let start = xml.find(&format!("<row r=\"{row}\"")).unwrap();
                let end = start + xml[start..].find("</row>").unwrap();
                xml.insert_str(end, &format!("<c r=\"{cell}\" t=\"inlineStr\"><is><t>{t}</t></is></c>"));
            }
            text = xml.into_bytes();
        }
        out.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        out.write_all(&text).unwrap();
    }
    out.finish().unwrap().into_inner()
}

/// Row `n` as it is called once `by` rows are inserted above row `from`.
fn lower(cell: &str, from: u32, by: u32) -> String {
    let at = cell.rfind(|c: char| !c.is_ascii_digit()).unwrap() + 1;
    let n: u32 = cell[at..].parse().unwrap();
    format!("{}{}", &cell[..at], if n >= from { n + by } else { n })
}

/// A formula of the tab `here` after rows are inserted in `tab`, as a spreadsheet rewrites it.
fn shifted(text: &str, here: &str, tab: &str, from: u32, by: u32) -> String {
    let (mut out, mut word, mut on, mut last) = (String::new(), String::new(), here.to_string(), here.to_string());
    for c in text.chars().chain(['\0']) {
        if c.is_ascii_alphanumeric() || c == '$' || c == '_' || c == '.' {
            word.push(c);
            continue;
        }
        let bare = word.replace('$', "");
        let letters = bare.chars().take_while(char::is_ascii_uppercase).count();
        let is_cell = (1..=3).contains(&letters) && bare.len() > letters && bare[letters..].chars().all(|c| c.is_ascii_digit());
        if c == '!' {
            on = word.clone();
        } else if is_cell {
            let sheet = if out.ends_with(':') { last.clone() } else { on.clone() };
            if sheet == tab {
                word = lower(&word, from, by);
            }
            (last, on) = (sheet, here.to_string());
        }
        out += &std::mem::take(&mut word);
        if c != '\0' {
            out.push(c);
        }
    }
    out
}

/// The file after someone inserted rows in one tab.
fn inserted(bytes: &[u8], tab: &str, from: u32, by: u32) -> Vec<u8> {
    let names = open_workbook_from_rs::<Xlsx<_>, _>(Cursor::new(bytes)).unwrap().sheet_names();
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut out = zip::ZipWriter::new(Cursor::new(vec![]));
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).unwrap();
        let name = f.name().unwrap().into_owned();
        let mut data = vec![];
        f.read_to_end(&mut data).unwrap();
        if let Some(n) = name.strip_prefix("xl/worksheets/sheet").and_then(|n| n.strip_suffix(".xml")?.parse::<usize>().ok()) {
            let here = &names[n - 1];
            let xml = String::from_utf8(data).unwrap();
            let mut new = String::new();
            for part in xml.split_inclusive('>') {
                let place = ["<row r=\"", "<c r=\""].into_iter().find(|p| part.starts_with(p)).filter(|_| here == tab);
                if let Some(p) = place {
                    let end = p.len() + part[p.len()..].find('"').unwrap();
                    let at = lower(&format!("_{}", &part[p.len()..end]), from, by);
                    new += &format!("{p}{}{}", &at[1..], &part[end..]);
                } else if let Some(text) = part.strip_suffix("</f>") {
                    new += &format!("{}</f>", shifted(text, here, tab, from, by));
                } else {
                    new += part;
                }
            }
            data = new.into_bytes();
        }
        out.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        out.write_all(&data).unwrap();
    }
    out.finish().unwrap().into_inner()
}

/// Where a figure of the model is, or for one that differs by case its cell for one case.
fn place(bytes: &[u8], key: &str) -> String {
    let mut b: Xlsx<_> = open_workbook_from_rs(Cursor::new(bytes)).unwrap();
    let r = b.worksheet_range("Sources").unwrap();
    r.rows().find(|row| row[0].to_string() == key).unwrap_or_else(|| panic!("no {key}"))[4].to_string()
}
fn formula(bytes: &[u8], place: &str) -> String {
    let mut b: Xlsx<_> = open_workbook_from_rs(Cursor::new(bytes)).unwrap();
    let (tab, cell) = place.split_once('!').unwrap();
    let n = cell.find(|c: char| c.is_ascii_digit()).unwrap();
    let col = cell[..n].bytes().fold(0, |n, c| n * 26 + u32::from(c - b'A' + 1)) - 1;
    b.worksheet_formula(tab).unwrap().get_value((cell[n..].parse::<u32>().unwrap() - 1, col)).unwrap().clone()
}
fn in_case(bytes: &[u8], key: &str, case: usize) -> String {
    let line = formula(bytes, &place(bytes, key));
    let list = formula(bytes, &line);
    let first = list.split(['(', ':']).nth(1).unwrap();
    let n = first.find(|c: char| c.is_ascii_digit()).unwrap();
    let (col, row) = (&first[..n], first[n..].parse::<usize>().unwrap());
    // Cases stand side by side, but for a line by year, where they are one under another.
    if key.contains('.') { format!("Cases!{col}{}", row + case) } else { format!("Cases!{}{row}", (col.as_bytes()[0] + case as u8) as char) }
}
/// The cell that a label stands beside.
fn beside(bytes: &[u8], tab: &str, label: &str, col: char) -> String {
    let mut b: Xlsx<_> = open_workbook_from_rs(Cursor::new(bytes)).unwrap();
    let r = b.worksheet_range(tab).unwrap();
    let row = (0..=r.end().unwrap().0).find(|&i| r.get_value((i, 0)).is_some_and(|x| x.to_string() == label)).unwrap_or_else(|| panic!("no {label}"));
    format!("{tab}!{col}{}", row + 1)
}

fn read(m: &CompanyModel, bytes: &[u8]) -> (Taken, Audit) {
    let r = Returned::read(bytes).unwrap();
    let t = m.take(&r);
    let a = m.audit(&r, &t);
    (t, a)
}
fn find(m: &CompanyModel, key: &str) -> CellId {
    m.model.find(key).unwrap_or_else(|| panic!("no {key}"))
}
fn get(m: &CompanyModel, s: &State, key: &str) -> f64 {
    m.model.get(s, find(m, key))
}
fn refused<'a>(t: &'a Taken, label: &str) -> &'a Refusal {
    t.refused.iter().find(|r| r.label.starts_with(label)).unwrap_or_else(|| panic!("{label} is not in {:?}", t.refused))
}
/// Every figure of two states is the same, a missing one too.
fn alike(m: &CompanyModel, a: &State, b: &State) {
    for c in m.model.ids() {
        let (x, y) = (m.model.get(a, c), m.model.get(b, c));
        assert!(x == y || x.is_nan() && y.is_nan() || common::close(x, y, 1e-9), "{}: {x} and {y}", m.model.cell(c).key);
    }
}

#[test]
fn an_untouched_workbook_has_nothing_to_report() {
    for m in [full("KO"), common::build("F", 50.0), common::build("JPM", 300.0), common::build("NFLX", 100.0)] {
        let (t, a) = read(&m, &m.to_xlsx(&m.start).unwrap());
        assert!(t.kept.is_empty() && t.refused.is_empty(), "{}: {:?} {:?}", m.ticker, t.kept, t.refused);
        assert!(a.is_sound() && a.limits.is_empty() && a.added.is_empty() && a.follow == 0, "{}: {:?} {:?} {:?} {:?} {:?}", m.ticker, a.limits, a.rewritten, a.apart, a.asks, a.added);
        for (case, was) in t.cases.iter().zip(m.cases(&m.start)) {
            assert_eq!(case.name, was.name);
            alike(&m, &case.state, &was.state);
        }
    }
}

#[test]
fn changes_survive_export_edit_import_and_export_again() {
    let m = full("KO");
    let first = m.to_xlsx(&m.start).unwrap();
    let edited = typed(&first, &[
        (&place(&first, "TaxRate.FY28E"), Put::Number(0.25)),
        (&place(&first, "MinimumCash"), Put::Number(150.3)),
        (&place(&first, "TermTurns"), Put::Formula("1+1.5", 2.5)),
        (&place(&first, "AverageInterest"), Put::Number(0.0)),
        (&in_case(&first, "GrowthShift", 1), Put::Number(0.04)),
        (&in_case(&first, "GrowthShock.FY28E", 3), Put::Number(-0.05)),
        (&beside(&first, "Summary", "Case to show, by its number", 'B'), Put::Number(2.0)),
        (&beside(&first, "Cases", "Case to show", 'B'), Put::Shows("2")),
        (&beside(&first, "Cases", "Case in use", 'B'), Put::Shows("2")),
    ]);
    let (t, _) = read(&m, &edited);
    assert!(t.refused.is_empty(), "{:?}", t.refused);
    let kept: Vec<_> = t.kept.iter().map(|c| (c.key.as_str(), c.case.as_deref(), c.now, c.formula)).collect();
    for want in [("TaxRate.FY28E", None, 0.25, false), ("MinimumCash", None, 150_300_000.0, false), ("TermTurns", None, 2.5, true), ("AverageInterest", None, 0.0, false), ("GrowthShift", Some("Upside"), 0.04, false), ("GrowthShock.FY28E", Some("Stress"), -0.05, false)] {
        assert!(kept.contains(&want), "no {want:?} in {kept:?}");
    }
    assert_eq!(kept.len(), 6);

    // The engine, given the same changes, comes to the same cases.
    let mut want = m.cases(&m.start);
    for (i, case) in want.iter_mut().enumerate() {
        let mut edits = vec![(find(&m, "TaxRate.FY28E"), 0.25), (find(&m, "MinimumCash"), 150.3e6), (find(&m, "TermTurns"), 2.5), (find(&m, "AverageInterest"), 0.0)];
        if i == 1 { edits.push((m.keys.growth_shift, 0.04)) }
        if i == 3 { edits.push((find(&m, "GrowthShock.FY28E"), -0.05)) }
        m.model.set(&mut case.state, &edits);
    }
    assert_eq!(t.live, 1);
    for (got, want) in t.cases.iter().zip(&want) {
        alike(&m, &got.state, &want.state);
    }

    // Written again and read again, nothing is lost and nothing is new. This is also the file as
    // Excel would have saved it, with everything worked out.
    let second = m.workbook(&t.cases, t.live).unwrap();
    let (again, a) = read(&m, &second);
    assert!(a.is_sound() && a.limits.is_empty(), "{:?} {:?} {:?}", a.limits, a.rewritten, a.apart);
    assert_eq!((again.kept.len(), again.refused.len(), again.live), (6, 0, 1));
    for (a, b) in again.cases.iter().zip(&t.cases) {
        alike(&m, &a.state, &b.state);
    }
    assert_eq!(second, m.workbook(&again.cases, again.live).unwrap());
}

#[test]
fn a_change_that_cannot_be_used_is_listed_with_the_reason_and_leaves_the_model_alone() {
    let m = full("KO");
    let first = m.to_xlsx(&m.start).unwrap();
    let edited = typed(&first, &[
        (&place(&first, "TaxRate.FY27E"), Put::Number(1.2)),
        (&place(&first, "TermTurns"), Put::Words("lots")),
        (&place(&first, "CovenantCushion"), Put::Nothing),
        (&place(&first, "AverageInterest"), Put::Number(0.5)),
        (&place(&first, "Sweep"), Put::Raw("<f>0.5+0.1</f>")),
        (&place(&first, "OfferPremium"), Put::Raw("<f>1/0</f><v></v>")),
        (&in_case(&first, "GrowthShift", 2), Put::Number(-3.0)),
        (&place(&first, "Revenue.FY24"), Put::Number(50_000.0)),
        (&place(&first, "OperatingIncome.FY28E"), Put::Number(9_999.0)),
        (&beside(&first, "Cases", "Case in use", 'B'), Put::Shows("9")),
    ]);
    let (t, _) = read(&m, &edited);
    assert!(t.kept.is_empty(), "{:?}", t.kept);
    for (label, why) in [
        ("Tax rate, FY27E", "from 0.0% to 100.0%"),
        ("Term loan", "not a number"),
        ("Leverage covenant", "blank"),
        ("Interest on average", "1 or 0"),
        ("Growth, every year in Downside", "from -100.0% to 100.0%"),
        ("Revenue, FY24", "filed"),
        ("Operating income, FY28E", "formula"),
        ("The case on show", "from 1 to 4"),
    ] {
        let label = if label == "Interest on average" { m.model.cell(find(&m, "AverageInterest")).label.clone() } else { label.into() };
        let r = refused(&t, &label);
        assert!(r.why.contains(why), "{r:?}");
        assert!(r.at.contains('!') || r.at == "Cases");
    }
    for key in ["Sweep", "OfferPremium"] {
        assert!(refused(&t, &m.model.cell(find(&m, key)).label).why.contains("no saved result"), "{key}");
    }
    assert_eq!(t.refused.len(), 10, "{:?}", t.refused);
    for (case, was) in t.cases.iter().zip(m.cases(&m.start)) {
        alike(&m, &case.state, &was.state);
    }
}

#[test]
fn every_limit_of_the_app_holds_for_a_workbook() {
    let m = common::build("KO", 93.59);
    let first = m.to_xlsx(&m.start).unwrap();
    for (key, inside, outside) in [("TerminalGrowth", 0.09, 0.11), ("OfferPremium", 2.9, 3.1), ("WaccShift", -0.2, -0.21), ("OptionYears", 0.1, 0.05), ("MinimumCash", 0.0, -1.0)] {
        let at = place(&first, key);
        let at = if formula_or_none(&first, &at).is_some() { in_case(&first, key, 0) } else { at };
        let (t, _) = read(&m, &typed(&first, &[(&at, Put::Number(inside))]));
        assert!(t.kept.len() == 1 && t.refused.is_empty(), "{key}: {:?} {:?}", t.kept, t.refused);
        let (t, _) = read(&m, &typed(&first, &[(&at, Put::Number(outside))]));
        assert!(t.kept.is_empty() && t.refused.len() == 1, "{key}: {:?} {:?}", t.kept, t.refused);
    }
}

fn formula_or_none(bytes: &[u8], place: &str) -> Option<String> {
    let bytes = bytes.to_vec();
    std::panic::catch_unwind(move || formula(&bytes, place)).ok().filter(|f| !f.is_empty())
}

#[test]
fn a_new_report_and_a_new_price_come_through_and_changes_stay() {
    let build = |company: &tieout_data::Company, price: f64| {
        let s = tieout_data::Statements::from_company(company, 10).unwrap();
        CompanyModel::build(company, &s, &common::market(price), &Options::default()).unwrap()
    };
    let now = common::company("KO");
    let then = now.as_of("2025-12-31".parse().unwrap());
    let (old, new) = (build(&then, 70.0), build(&now, 93.59));
    assert!(old.forecast_labels[0] != new.forecast_labels[0], "a year has been reported since");
    let first = old.to_xlsx(&old.start).unwrap();
    let gone = format!("TaxRate.{}", old.forecast_labels[0]);
    let edited = typed(&first, &[
        (&place(&first, &gone), Put::Number(0.3)),
        (&place(&first, "TaxRate.FY28E"), Put::Number(0.25)),
        (&in_case(&first, "MarginShift", 1), Put::Number(0.01)),
    ]);
    let (t, a) = read(&new, &edited);
    assert_eq!(t.kept.len(), 2, "{:?}", t.kept);
    assert!(t.refused.len() == 1 && t.refused[0].why.contains("no such assumption any more"), "{:?}", t.refused);
    assert!(a.limits.len() == 1 && a.limits[0].contains("changed since"), "{:?}", a.limits);
    // Nobody touched the price, so it is today's.
    let base = &t.cases[0].state;
    assert_eq!((get(&new, base, "Price"), get(&new, base, "TaxRate.FY28E")), (93.59, 0.25));
    assert_eq!(get(&new, &t.cases[1].state, "MarginShift"), 0.01);
    let mut want = new.start.clone();
    new.model.set(&mut want, &[(find(&new, "TaxRate.FY28E"), 0.25)]);
    alike(&new, base, &want);

    // The same reports at another price: the file is compared in full and is sound.
    let dearer = build(&then, 90.0);
    let (t, a) = read(&dearer, &first);
    assert!(t.kept.is_empty() && t.refused.is_empty() && a.is_sound() && a.limits.is_empty(), "{:?} {:?} {:?} {:?}", t.refused, a.limits, a.rewritten, a.apart);
}

#[test]
fn faults_of_every_kind_are_found_where_they_start() {
    let m = full("KO");
    let first = m.to_xlsx(&m.start).unwrap();
    let audit = |cells: &[(&str, Put)]| read(&m, &typed(&first, cells)).1;
    let sales = place(&first, "Revenue.FY28E");

    let a = audit(&[(&sales, Put::Number(50_000.0))]);
    assert!(a.rewritten.len() == 1 && a.rewritten[0].at == sales && a.rewritten[0].now == "50000" && a.rewritten[0].breaks_row, "{:?}", a.rewritten);

    let other = format!("{}*1.01", formula(&first, &sales).replace('&', "&amp;"));
    let shown = m.model.get(&m.start, find(&m, "Revenue.FY28E")) / 1e6;
    let a = audit(&[(&sales, Put::Formula(&other, shown))]);
    assert!(a.rewritten.len() == 1 && a.rewritten[0].now.ends_with("*1.01") && a.rewritten[0].breaks_row, "{:?}", a.rewritten);

    // A figure that was not worked out again is said once, and not for all that reads it.
    let a = audit(&[(&sales, Put::Shows("50000"))]);
    assert!(a.apart.len() == 1 && a.apart[0].at == sales && a.apart[0].workbook == 50_000.0 && !a.is_sound(), "{:?}", a.apart);
    let a = audit(&[(&sales, Put::Shows(&format!("{:?}", shown * (1.0 + 1e-7))))]);
    assert_eq!(a.apart.len(), 1);
    let a = audit(&[(&sales, Put::Shows("#DIV/0!"))]);
    assert!(a.apart.len() == 1 && a.apart[0].workbook.is_nan() && a.apart[0].engine.is_finite(), "{:?}", a.apart);

    let check = beside(&first, "Summary", "The value per share is a number", 'B');
    let a = audit(&[(&check, Put::Shows("LOOK"))]);
    assert!(a.asks.iter().any(|x| x.at == check && !x.engine) && !a.is_sound(), "{:?}", a.asks);

    let trial = beside(&first, "Cases", "Tried by Excel while it fills the comparison. Leave at zero", 'B');
    let a = audit(&[(&trial, Put::Number(2.0))]);
    assert!(a.settings.len() == 1 && a.settings[0].at == trial, "{:?}", a.settings);

    // A note does no harm, but it does not come along.
    let a = audit(&[("Value!Z5", Put::Words("ask about fairlife"))]);
    assert!(a.is_sound() && a.added == [("Value".to_string(), 1)], "{:?}", a.added);
}

#[test]
fn a_formula_shared_with_its_neighbour_as_excel_saves_it_is_the_same_formula() {
    let m = common::build("KO", 93.59);
    let first = m.to_xlsx(&m.start).unwrap();
    let at = ["FY28E", "FY29E"].map(|y| place(&first, &format!("OperatingIncome.{y}")));
    let v = ["FY28E", "FY29E"].map(|y| get(&m, &m.start, &format!("OperatingIncome.{y}")) / 1e6);
    let cell = |i: usize| at[i].split_once('!').unwrap().1;
    let one = format!("<f t=\"shared\" ref=\"{}:{}\" si=\"0\">{}</f><v>{:?}</v>", cell(0), cell(1), formula(&first, &at[0]), v[0]);
    let two = format!("<f t=\"shared\" si=\"0\"/><v>{:?}</v>", v[1]);
    let (_, a) = read(&m, &typed(&first, &[(&at[0], Put::Raw(&one)), (&at[1], Put::Raw(&two))]));
    assert!(a.is_sound() && a.limits.is_empty(), "{:?} {:?}", a.rewritten, a.apart);
}

#[test]
fn rows_can_be_inserted_without_losing_a_change_or_hiding_a_fault() {
    let m = common::build("KO", 93.59);
    let first = m.to_xlsx(&m.start).unwrap();
    let sales = place(&first, "Revenue.FY28E");
    let edited = typed(&first, &[(&place(&first, "TermTurns"), Put::Number(2.5)), (&in_case(&first, "GrowthShift", 1), Put::Number(0.04)), (&sales, Put::Number(50_000.0))]);
    for (tab, bytes) in [("Forecast", &first), ("Forecast", &edited), ("Cases", &edited), ("Filings", &edited), ("LBO", &edited), ("Value", &edited)] {
        let (t, a) = read(&m, &inserted(bytes, tab, 6, 2));
        assert!(a.limits.is_empty(), "{tab}: {:?}", a.limits);
        if bytes == &first {
            assert!(t.kept.is_empty() && t.refused.is_empty() && a.is_sound(), "{tab}: {:?} {:?} {:?}", t.refused, a.rewritten, a.apart);
            continue;
        }
        let kept: Vec<_> = t.kept.iter().map(|c| (c.key.as_str(), c.now)).collect();
        assert_eq!(kept, [("GrowthShift", 0.04), ("TermTurns", 2.5)], "{tab}");
        let at = if tab == "Forecast" { lower(&sales, 6, 2) } else { sales.clone() };
        assert!(a.rewritten.len() == 1 && a.rewritten[0].at == at, "{tab}: {:?}", a.rewritten);
        assert_eq!(t.refused.len(), 1, "{tab}: {:?}", t.refused);
    }
}

#[test]
fn a_figure_typed_over_its_link_to_the_cases_counts_for_every_case() {
    let m = common::build("KO", 93.59);
    let first = m.to_xlsx(&m.start).unwrap();
    let at = place(&first, "GrowthShift");
    let (t, _) = read(&m, &typed(&first, &[(&at, Put::Number(0.02))]));
    assert!(t.kept.len() == 1 && t.kept[0].case.is_none(), "{:?}", t.kept);
    assert!(t.cases.iter().all(|c| m.model.get(&c.state, m.keys.growth_shift) == 0.02));
    // A formula could mean something else in each.
    let (t, _) = read(&m, &typed(&first, &[(&at, Put::Formula("Cases!B20+0.01", 0.02))]));
    assert!(t.kept.is_empty() && t.refused[0].why.contains("Cases tab"), "{:?}", t.refused);
}

#[test]
fn a_case_a_person_added_comes_back_whole_and_names_can_be_changed() {
    let m = full("KO");
    let mut cases = m.cases(&m.start);
    let mut own = Case { name: "Turnaround".into(), about: "Started as a copy of Upside".into(), ..cases[1].clone() };
    for (key, x) in [("PayoutRate.FY27E", 0.5), ("TermTurns", 0.6), ("Synergies", 5e8)] {
        let c = find(&m, key);
        m.model.set(&mut own.state, &[(c, x)]);
        own.own.insert(c, x);
    }
    cases.push(own);
    let bytes = m.workbook(&cases, 4).unwrap();
    let (t, a) = read(&m, &bytes);
    assert!(t.refused.is_empty() && a.is_sound() && a.limits.is_empty(), "{:?} {:?} {:?}", t.refused, a.rewritten, a.apart);
    assert_eq!((t.live, t.cases[4].name.as_str()), (4, "Turnaround"));
    for (got, want) in t.cases.iter().zip(&cases) {
        alike(&m, &got.state, &want.state);
    }
    assert!(t.cases[4].own.contains_key(&find(&m, "Synergies")) && t.cases[0].own.is_empty());

    let head = formula(&bytes, "Sources!Q4");
    let (t, _) = read(&m, &typed(&bytes, &[(&head, Put::Words("Bull"))]));
    assert_eq!(t.cases[1].name, "Bull");
}

#[test]
fn a_figure_no_source_gave_can_be_typed_in_the_workbook() {
    let m = common::build("F", 50.0);
    assert!(get(&m, &m.start, "Debt").is_nan());
    let first = m.to_xlsx(&m.start).unwrap();
    let (t, _) = read(&m, &typed(&first, &[(&place(&first, "Debt"), Put::Number(150_000.0))]));
    assert!(t.kept.len() == 1 && t.kept[0].was.is_nan() && t.kept[0].now == 150e9 && t.refused.is_empty(), "{:?} {:?}", t.kept, t.refused);
    assert!(m.model.get(&t.cases[0].state, m.keys.value).is_finite());
}

#[test]
fn a_file_that_is_not_ours_is_refused_in_words() {
    let why = |b: &[u8]| Returned::read(b).err().unwrap().to_string();
    assert!(why(b"not a workbook").contains("cannot be read"));
    let mut book = rust_xlsxwriter::Workbook::new();
    book.add_worksheet().write(0, 0, "Key").unwrap();
    assert!(why(&book.save_to_buffer().unwrap()).contains("not a workbook from Tieout"));
    // One from before there was anything to tell changes by.
    let m = common::build("KO", 93.59);
    let old = typed(&m.to_xlsx(&m.start).unwrap(), &[("Sources!O4", Put::Words("Remarks"))]);
    assert!(why(&old).contains("written before"), "{}", why(&old));
}
