//! The exported workbook, read back by a separate reader.
mod common;

use std::collections::HashSet;
use std::io::{Cursor, Read};

use calamine::{Data, Reader, Xlsx, open_workbook_from_rs};
use tieout_engine::State;
use tieout_models::{CompanyModel, Options, Party};

type Book = Xlsx<Cursor<Vec<u8>>>;

fn open(m: &CompanyModel, s: &State) -> Book {
    open_workbook_from_rs(Cursor::new(m.to_xlsx(s).unwrap())).unwrap()
}

fn full(t: &str, peers: &[&str], target: &str) -> CompanyModel {
    let party = |t: &str| Party::from_model(&common::build(t, 80.0));
    common::build_with(t, 93.59, &Options { peers: peers.iter().map(|t| party(t)).collect(), target: Some(party(target)), ..Default::default() })
}

/// `Forecast!F12` as a sheet name and a row and column from zero.
fn spot(text: &str) -> (String, (u32, u32)) {
    let (sheet, cell) = text.split_once('!').unwrap();
    let letters = cell.chars().take_while(char::is_ascii_alphabetic).fold(0, |n, c| n * 26 + (c as u32 - 'A' as u32 + 1));
    let row: u32 = cell.trim_start_matches(|c: char| c.is_ascii_alphabetic()).parse().unwrap();
    (sheet.into(), (row - 1, letters - 1))
}

/// Key, kind and place of every cell of the model, from the Sources tab.
fn places(b: &mut Book) -> Vec<(String, String, String)> {
    let r = b.worksheet_range("Sources").unwrap();
    let text = |x: Option<&Data>| x.map_or(String::new(), |x| x.to_string());
    let head = (0..10).find(|&i| text(r.get_value((i, 0))) == "Key").unwrap();
    (head + 1..=r.end().unwrap().0).map(|i| (text(r.get_value((i, 0))), text(r.get_value((i, 3))), text(r.get_value((i, 4))))).collect()
}

fn check(m: &CompanyModel, s: &State) {
    let mut b = open(m, s);
    let all = places(&mut b);
    assert_eq!(all.len(), m.model.ids().count());
    assert_eq!(all.iter().map(|x| &x.2).collect::<HashSet<_>>().len(), all.len(), "two cells share a place");
    let sheets: std::collections::HashMap<_, _> = b.worksheets().into_iter().collect();
    for (key, _, place) in &all {
        let (sheet, at) = spot(place);
        let want = m.model.get(s, m.model.find(key).unwrap());
        match sheets[&sheet].get_value(at) {
            Some(Data::Float(x)) => assert!((x - want).abs() <= 1e-12 * want.abs(), "{key} at {place}: {x} for {want}"),
            Some(Data::Error(_)) => assert!(!want.is_finite(), "{key} at {place}"),
            x => panic!("{key} at {place} holds {x:?}"),
        }
    }
}

#[test]
fn every_cell_of_the_model_has_one_place_and_its_value_is_there() {
    let m = full("KO", &["NUE", "DAL", "HD"], "DAL");
    check(&m, &m.start);
    let mut s = m.start.clone();
    m.model.set(&mut s, &[(m.keys.growth_shift, 0.03), (m.keys.wacc_shift, 0.01)]);
    check(&m, &s);
    for t in ["F", "NFLX", "JPM", "SCHW"] {
        let m = common::build(t, 100.0);
        check(&m, &m.start);
    }
}

#[test]
fn there_is_a_tab_for_every_screen_with_rows() {
    let m = full("KO", &["NUE"], "DAL");
    assert_eq!(
        open(&m, &m.start).sheet_names(),
        ["Summary", "Filings", "Forecast", "Capital", "Value", "Peers", "LBO", "Merger", "Range", "Credit", "Risk", "Options", "Workings", "Sources"]
    );
    let m = common::build("JPM", 300.0);
    assert_eq!(open(&m, &m.start).sheet_names(), ["Summary", "Filings", "Forecast", "Capital", "Value", "Risk", "Workings", "Sources"]);
    // Nothing to buy, so no merger to show.
    let m = common::build("KO", 93.59);
    assert!(!open(&m, &m.start).sheet_names().contains(&"Merger".to_string()));
}

#[test]
fn an_assumption_is_typed_once_and_the_levers_are_on_the_value_tab() {
    let m = full("KO", &["NUE"], "DAL");
    let mut b = open(&m, &m.start);
    let all = places(&mut b);
    let at = |k: &str| all.iter().find(|x| x.0 == k).unwrap();
    for k in ["GrowthShift", "MarginShift", "WaccShift", "TerminalGrowth", "ExitShift"] {
        assert_eq!(at(k).1, "assumption");
        assert!(at(k).2.starts_with("Value!"), "{k} is at {}", at(k).2);
    }
    // The capital tab shows the same lever as a link.
    let formulas = b.worksheet_formula("Capital").unwrap();
    assert!(formulas.used_cells().any(|(_, _, f)| *f == at("WaccShift").2), "no link to {}", at("WaccShift").2);
}

#[test]
fn formulas_read_as_a_person_would_write_them() {
    let m = full("KO", &["NUE", "DAL", "HD"], "DAL");
    let mut b = open(&m, &m.start);
    let all = places(&mut b);
    let at = |k: &str| all.iter().find(|x| x.0 == k).unwrap().2.clone();
    let mut read = |k: &str| {
        let (sheet, x) = spot(&at(k));
        b.worksheet_formula(&sheet).unwrap().get_value(x).unwrap().clone()
    };
    let short = |k: &str| at(k).split_once('!').unwrap().1.to_string();
    let grown = format!("{}*(1+{}+{}+{})", short("Revenue.FY26E"), short("GrowthRate.FY27E"), at("GrowthShift"), at("GrowthShock.FY27E"));
    assert_eq!(read("Revenue.FY27E"), grown);
    assert!(read("StatMedian.EvEbitda").starts_with("_xlfn.AGGREGATE(16,6,"));
    assert_eq!(read("ValuePerShare"), format!("{}/{}", short("EquityValue"), short("DilutedCount")));
}

#[test]
fn names_that_a_spreadsheet_would_misread_are_written_as_text() {
    let mut m = common::build("KO", 93.59);
    m.book.name = "=A&B <\"Co\">".into();
    m.book.ticker = "BRK-B".into();
    let mut b = open(&m, &m.start);
    let r = b.worksheet_range("Summary").unwrap();
    assert!(r.used_cells().any(|(_, _, x)| x.to_string() == "=A&B <\"Co\">"));
}

/// Part of the raw file.
fn part(m: &CompanyModel, name: &str) -> String {
    part_of(m, &m.start, name)
}

fn part_of(m: &CompanyModel, s: &State, name: &str) -> String {
    let mut z = zip::ZipArchive::new(Cursor::new(m.to_xlsx(s).unwrap())).unwrap();
    let mut s = String::new();
    z.by_name(name).unwrap().read_to_string(&mut s).unwrap();
    s
}

#[test]
fn the_file_carries_no_name_and_allows_the_interest_loop() {
    let m = common::build("KO", 93.59);
    let core = part(&m, "docProps/core.xml");
    assert!(core.contains("<dc:creator>Tieout</dc:creator>"), "{core}");
    assert!(part(&m, "xl/workbook.xml").contains("iterate=\"1\""));
    // The same model gives the same file.
    assert_eq!(m.to_xlsx(&m.start).unwrap(), m.to_xlsx(&m.start).unwrap());
}

#[test]
fn value_is_shown_across_the_discount_rate_and_growth_as_live_tables() {
    for (t, tables) in [("KO", 2), ("JPM", 2)] {
        let m = common::build(t, 93.59);
        let xml = part(&m, "xl/worksheets/sheet5.xml");
        assert_eq!(xml.matches("t=\"dataTable\"").count(), tables, "{t}");
    }
    let m = common::build("KO", 93.59);
    let mut b = open(&m, &m.start);
    let r = b.worksheet_range("Value").unwrap();
    let want = m.grid(&m.start, &[-0.01, -0.005, 0.0, 0.005, 0.01], &[-0.01, -0.005, 0.0, 0.005, 0.01]);
    let near = |x: &Data, w: f64| matches!(x, Data::Float(v) if (v / w - 1.0).abs() < 1e-12);
    let rows: Vec<_> = r.rows().filter(|row| want.iter().any(|w| row.windows(5).any(|x| x.iter().zip(w).all(|(x, w)| near(x, *w))))).collect();
    assert_eq!(rows.len(), 5);
}

#[test]
fn a_switch_on_the_summary_clears_an_error_caught_in_a_loop() {
    // Excel feeds a loop its own last answer, so a mistyped figure would stay in it for ever.
    let m = common::build("KO", 93.59);
    let mut b = open(&m, &m.start);
    let summary = b.worksheet_range("Summary").unwrap();
    let row = summary.used_cells().find(|(_, _, x)| x.to_string().starts_with("Circuit breaker")).unwrap().0;
    assert_eq!(summary.get_value((row as u32, 1)), Some(&Data::Float(0.0)));
    let guard = format!("IF(Summary!B{}>0,0,", row + 1);
    let mut seen = 0;
    for (key, _, place) in places(&mut b) {
        let (sheet, at) = spot(&place);
        let closes = m.model.cell(m.model.find(&key).unwrap()).loop_start().is_some();
        if closes {
            let f = b.worksheet_formula(&sheet).unwrap().get_value(at).unwrap().clone();
            assert!(f.starts_with(&guard), "{key}: {f}");
            seen += 1;
        }
    }
    assert!(seen > 3);
    // A bank has no loop to break.
    let m = common::build("JPM", 300.0);
    let summary = open(&m, &m.start).worksheet_range("Summary").unwrap();
    assert!(!summary.used_cells().any(|(_, _, x)| x.to_string().starts_with("Circuit breaker")));
}

#[test]
fn an_error_in_the_model_fails_the_checks_instead_of_passing_as_not_applicable() {
    for t in ["KO", "F", "JPM"] {
        let m = common::build(t, 50.0);
        let mut b = open(&m, &m.start);
        let shown = b.worksheet_range("Summary").unwrap();
        let formulas = b.worksheet_formula("Summary").unwrap();
        let at = |label: &str| shown.used_cells().find(|(_, _, x)| x.to_string() == label).unwrap().0 as u32;
        let (first, last) = (at("Checks") + 1, at("Together"));
        assert_eq!(shown.get_value((first, 0)).unwrap().to_string(), "The value per share is a number");
        assert!(formulas.get_value((first, 1)).unwrap().starts_with("IF(ISNUMBER(Value!"));
        for row in first + 1..last {
            let f = formulas.get_value((row, 1)).unwrap();
            let fallback = if shown.get_value((row, 1)).unwrap().to_string() == "n/a" { "\"n/a\")" } else { "\"LOOK\")" };
            assert!(f.ends_with(fallback), "{t}: {f}");
        }
    }
}

#[test]
fn the_range_chart_reads_left_to_right_and_top_to_bottom() {
    let m = full("KO", &["NUE", "DAL", "HD"], "DAL");
    let chart = (1..9).map(|n| part(&m, &format!("xl/charts/chart{n}.xml"))).find(|x| x.contains("<c:barDir val=\"bar\"/>")).unwrap();
    let axis = |tag: &str| chart.split(&format!("<c:{tag}>")).nth(1).unwrap().split(&format!("</c:{tag}>")).next().unwrap().to_string();
    assert!(axis("catAx").contains("<c:orientation val=\"maxMin\"/>"), "the first method belongs on top");
    assert!(axis("valAx").contains("<c:orientation val=\"minMax\"/>"), "higher values belong on the right");
    assert!(axis("valAx").contains("$#,##0"));
}

#[test]
fn the_margin_in_the_summary_chart_has_an_axis_in_percent() {
    let m = full("KO", &["NUE", "DAL", "HD"], "DAL");
    assert!(part(&m, "xl/charts/chart1.xml").contains("formatCode=\"0%\""));
}

#[test]
fn the_tables_step_away_from_the_levers_and_never_vary_the_levers_themselves() {
    // Headings that name a rate would stay behind when the rate is changed in Excel.
    for (t, exit) in [("KO", "ExitShift"), ("JPM", "ExitShift"), ("NFLX", "ExitShift")] {
        let m = common::build(t, 93.59);
        let mut b = open(&m, &m.start);
        let levers: Vec<String> = places(&mut b).into_iter().filter(|x| ["WaccShift", "TerminalGrowth", exit].contains(&x.0.as_str())).map(|x| x.2.replace("Value!", "")).collect();
        assert_eq!(levers.len(), 3);
        let xml = part(&m, "xl/worksheets/sheet5.xml");
        let inputs: Vec<&str> = xml.split("t=\"dataTable\"").skip(1).flat_map(|x| x.split("/>").next().unwrap().split(['"', ' ']).skip_while(|w| !w.starts_with("r1="))).filter(|w| w.starts_with(char::is_uppercase)).collect();
        assert_eq!(inputs.len(), 3, "{t}: {inputs:?}");
        let value = b.worksheet_range("Value").unwrap();
        for i in inputs {
            assert!(!levers.contains(&i.to_string()), "{t}: a table varies the lever {i}");
            assert_eq!(value.get_value(spot(&format!("Value!{i}")).1), Some(&Data::Float(0.0)));
        }
    }
}

#[test]
fn a_missing_value_in_a_table_is_no_formula_of_its_own() {
    // Excel fills a table. A formula inside it would stand in the way, and stay after the missing figure is typed.
    let m = common::build("F", 12.0);
    assert!(m.model.get(&m.start, m.keys.value).is_nan());
    let xml = part(&m, "xl/worksheets/sheet5.xml");
    for t in xml.split("<f t=\"dataTable\" ref=\"").skip(1) {
        let (first, last) = t.split('"').next().unwrap().split_once(':').unwrap();
        let ((_, (r0, c0)), (_, (r1, c1))) = (spot(&format!("V!{first}")), spot(&format!("V!{last}")));
        for r in r0..=r1 {
            for c in c0..=c1 {
                let name = format!("{}{}", (b'A' + c as u8) as char, r + 1);
                let cell = xml.split(&format!("<c r=\"{name}\"")).nth(1).unwrap().split("</c>").next().unwrap();
                assert!(cell.contains("t=\"e\"") && cell.contains("<v>#N/A</v>"), "{name}: {cell}");
                assert!(!cell.contains("NA()"), "{name}: {cell}");
            }
        }
    }
}

#[test]
fn what_was_changed_in_the_app_says_so_and_what_it_was() {
    let m = common::build("KO", 93.59);
    let text = |b: &mut Book, tab: &str| b.worksheet_range(tab).unwrap().used_cells().map(|(_, _, x)| x.to_string()).collect::<Vec<_>>();
    let mut b = open(&m, &m.start);
    for tab in b.sheet_names() {
        assert!(!text(&mut b, &tab).iter().any(|x| x.contains("changed in the app")), "{tab}");
    }
    let mut s = m.start.clone();
    let rate = m.model.find("RiskFree").unwrap();
    let was = m.model.get(&s, rate);
    m.model.set(&mut s, &[(rate, 0.08), (m.model.find("GrowthRate.FY28E").unwrap(), 0.07)]);
    let mut b = open(&m, &s);
    let note = format!("changed in the app; it was {:.1}%", was * 100.0);
    for tab in ["Capital", "Sources"] {
        assert!(text(&mut b, tab).contains(&note), "{tab}: {note}");
    }
    assert!(text(&mut b, "Forecast").iter().any(|x| x.starts_with("changed in the app: FY28E was ")));
    assert!(text(&mut b, "Summary").iter().any(|x| x.starts_with("2 figures were changed in the app: ") && x.contains(&format!("8.0% (was {:.1}%)", was * 100.0))));
}

#[test]
fn the_range_puts_the_lower_value_first_and_draws_losses_below_zero() {
    let m = full("F", &["NUE", "DAL", "HD"], "DAL");
    let mut s = m.start.clone();
    m.model.set(&mut s, &[(m.model.find("Debt").unwrap(), 150e9), (m.keys.margin_shift, -0.05)]);
    let r = open(&m, &s).worksheet_range("Range").unwrap();
    let get = |row: u32, col: u32| if let Some(Data::Float(x)) = r.get_value((row, col)) { Some(*x) } else { None };
    let (mut below, mut rows) = (0, 0);
    for row in 4..12 {
        let (Some(low), Some(high)) = (get(row, 1), get(row, 3)) else { continue };
        assert!(low <= high, "row {}: {low} to {high}", row + 1);
        let drawn: Vec<f64> = (11..16).map(|c| get(row, c).unwrap()).collect();
        // Bars of one sign are stacked outwards from zero.
        assert!((drawn[0].max(0.0) + drawn[1] + drawn[2] - high.max(0.0)).abs() < 1e-9, "{low} {high} {drawn:?}");
        assert!((drawn[0].min(0.0) + drawn[3] + drawn[4] - low.min(0.0)).abs() < 1e-9, "{low} {high} {drawn:?}");
        assert!((drawn[1] + drawn[2] - drawn[3] - drawn[4] - (high - low)).abs() < 1e-9, "{low} {high} {drawn:?}");
        rows += 1;
        below += usize::from(low < 0.0);
    }
    assert!(rows > 3 && below > 0, "{rows} rows, {below} below zero");
}
