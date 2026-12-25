//! The exported workbook, read back by a separate reader.
mod common;

use std::collections::HashSet;
use std::io::{Cursor, Read};

use calamine::{Data, Reader, Xlsx, open_workbook_from_rs};
use tieout_engine::{State, Unit};
use tieout_models::{Case, CompanyModel, Down, Options, Party, SheetId};

type Book = Xlsx<Cursor<Vec<u8>>>;

fn open(m: &CompanyModel, s: &State) -> Book {
    open_workbook_from_rs(Cursor::new(m.to_xlsx(s).unwrap())).unwrap()
}

fn full(t: &str, peers: &[&str], target: &str) -> CompanyModel {
    let party = |t: &str| Party::from_model(&common::build(t, 80.0));
    common::build_with(t, 93.59, &Options { peers: peers.iter().map(|t| party(t)).collect(), target: Some(party(target)), ..Default::default() })
}

/// Money and shares are held in millions.
fn held(m: &CompanyModel, key: &str, x: f64) -> f64 {
    if matches!(m.model.cell(m.model.find(key).unwrap()).unit, Unit::Money | Unit::Shares) { x / 1e6 } else { x }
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
        let want = held(m, key, m.model.get(s, m.model.find(key).unwrap()));
        match sheets[&sheet].get_value(at) {
            Some(Data::DateTime(x)) => assert_eq!(x.as_f64(), want, "{key} at {place}"),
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
        ["Summary", "Cases", "Filings", "Forecast", "Stub", "Capital", "Value", "Peers", "LBO", "Merger", "Range", "Credit", "Risk", "Options", "Interest", "Workings", "Sources"]
    );
    let m = common::build("JPM", 300.0);
    assert_eq!(open(&m, &m.start).sheet_names(), ["Summary", "Cases", "Filings", "Forecast", "Stub", "Capital", "Value", "Risk", "Workings", "Sources"]);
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
    // What every year reads has dollars. What moves along with the year has none.
    let fixed = |k: &str| {
        let (sheet, cell) = at(k).split_once('!').map(|(a, b)| (a.to_string(), b.to_string())).unwrap();
        let n = cell.find(|c: char| c.is_ascii_digit()).unwrap();
        format!("{sheet}!${}${}", &cell[..n], &cell[n..])
    };
    let grown = format!("{}*(1+{}+{}+{})", short("Revenue.FY26E"), short("GrowthRate.FY27E"), fixed("GrowthShift"), at("GrowthShock.FY27E"));
    assert_eq!(read("Revenue.FY27E"), grown);
    // The first year is what was reported and what is left of it.
    assert_eq!(read("Revenue.FY26E"), format!("{}+{}", at("Revenue.9M FY26"), at("Revenue.Q4 FY26E")));
    assert!(read("DebtSpread").starts_with("LOOKUP("));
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

/// A tab as it is in the file.
fn tab(m: &CompanyModel, name: &str) -> String {
    let i = open(m, &m.start).sheet_names().iter().position(|n| n == name).unwrap();
    part(m, &format!("xl/worksheets/sheet{}.xml", i + 1))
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
fn the_file_carries_no_name_and_needs_no_setting() {
    let m = common::build("KO", 93.59);
    let core = part(&m, "docProps/core.xml");
    assert!(core.contains("<dc:creator>Tieout</dc:creator>"), "{core}");
    // Excel takes the setting for loops from whichever workbook is open first, so this one must do without.
    assert!(!part(&m, "xl/workbook.xml").contains("iterate"));
    // The same model gives the same file.
    assert_eq!(m.to_xlsx(&m.start).unwrap(), m.to_xlsx(&m.start).unwrap());
}

#[test]
fn value_is_shown_across_the_discount_rate_and_growth_as_live_tables() {
    for (t, tables) in [("KO", 2), ("JPM", 2)] {
        let m = common::build(t, 93.59);
        let xml = tab(&m, "Value");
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

/// The columns with the headings of each year, by tab.
fn years(b: &mut Book, tab: &str) -> std::collections::HashMap<String, u32> {
    let r = b.worksheet_range(tab).unwrap();
    r.used_cells().map(|(_, c, x)| (x.to_string(), c as u32)).filter(|(x, c)| *c > 0 && x.starts_with("FY") && x.len() <= 5).collect()
}

#[test]
fn a_year_has_the_same_column_on_every_tab() {
    let m = full("KO", &["NUE", "DAL", "HD"], "DAL");
    let mut b = open(&m, &m.start);
    let ruler = years(&mut b, "Forecast");
    assert!(ruler.len() >= 8, "{ruler:?}");
    for tab in ["Summary", "Cases", "LBO", "Merger", "Credit", "Risk", "Interest", "Workings"] {
        let here = years(&mut b, tab);
        assert!(here.len() > 3, "{tab}: {here:?}");
        for (year, col) in here {
            assert_eq!(ruler.get(&year).copied().unwrap_or(col), col, "{year} on {tab}");
        }
    }
}

#[test]
fn interest_is_worked_out_in_passes_that_settle() {
    let m = full("KO", &["NUE"], "DAL");
    for average in [1.0, 0.0] {
        let mut s = m.start.clone();
        m.model.set(&mut s, &[(m.model.find("AverageInterest").unwrap(), average)]);
        let mut b = open(&m, &s);
        let all = places(&mut b);
        let (values, formulas) = (b.worksheet_range("Interest").unwrap(), b.worksheet_formula("Interest").unwrap());
        let mut seen = 0;
        for (key, _, place) in &all {
            let id = m.model.find(key).unwrap();
            if m.model.cell(id).loop_start().is_none() {
                continue;
            }
            // The model takes the last pass, which is where the app's own solver ends.
            let (sheet, at) = spot(place);
            let link = b.worksheet_formula(&sheet).unwrap().get_value(at).unwrap().clone();
            let (tab, last) = spot(&link);
            assert_eq!(tab, "Interest", "{key}: {link}");
            let Some(Data::Float(x)) = values.get_value(last) else { panic!("{key}: nothing at {link}") };
            let want = held(&m, key, m.model.get(&s, id));
            assert!((x - want).abs() <= 1e-9 * want.abs().max(1.0), "{key}: {x} for {want}");
            assert!(formulas.get_value(last).unwrap().contains(['*', '+']), "a pass works it out");
            seen += 1;
        }
        assert!(seen >= 20, "{seen}");
        let moved: Vec<_> = (0..=values.end().unwrap().0).filter(|&r| values.get_value((r, 0)).is_some_and(|x| x.to_string().ends_with("moved in the last pass"))).collect();
        assert_eq!(moved.len(), 4);
        for r in moved {
            for x in (1..12).filter_map(|c| if let Some(Data::Float(x)) = values.get_value((r, c)) { Some(*x) } else { None }) {
                assert!(x.abs() < 1e-6, "row {}: {x}", r + 1);
            }
        }
    }
    // The switch is a choice of two, not a number to type.
    assert!((1..=15).any(|i| part(&m, &format!("xl/worksheets/sheet{i}.xml")).contains("<formula1>\"1,0\"</formula1>")));
    // A bank earns interest instead of owing it on what it borrows, so it has no loop.
    let m = common::build("JPM", 300.0);
    assert!(!open(&m, &m.start).sheet_names().contains(&"Interest".to_string()));
}

#[test]
fn a_figure_is_called_filed_only_if_there_is_a_filing_to_open() {
    for t in ["KO", "JPM"] {
        let m = if t == "KO" { full(t, &["NUE"], "DAL") } else { common::build(t, 300.0) };
        let r = open(&m, &m.start).worksheet_range("Sources").unwrap();
        let mut seen = std::collections::HashMap::new();
        for row in 4..=r.end().unwrap().0 {
            let text = |c| r.get_value((row, c)).map_or(String::new(), |x| x.to_string());
            *seen.entry(text(3)).or_insert(0) += 1;
            assert_eq!(text(3) == "filed", !text(9).is_empty(), "{} is {}, from filing {:?}", text(0), text(3), text(9));
        }
        assert!(seen["filed"] > 100 && seen["given"] > 5, "{t}: {seen:?}");
    }
}

#[test]
fn every_tab_shows_in_its_heading_whether_the_checks_pass() {
    for (t, want) in [("KO", "Base case. Checks: all pass. Questions: 0"), ("F", "Base case. Checks: look at the Summary. Questions: 1")] {
        let m = common::build(t, 50.0);
        let mut b = open(&m, &m.start);
        for tab in b.sheet_names() {
            // Where a return is shown that rests on money no one has promised, the heading says that too.
            let more = if t == "F" && tab == "LBO" { ". The return holds only if new money is put in" } else { "" };
            assert_eq!(b.worksheet_range(&tab).unwrap().get_value((2, 0)).unwrap().to_string(), format!("{want}{more}"), "{t} {tab}");
            let f = b.worksheet_formula(&tab).unwrap().get_value((2, 0)).unwrap().clone();
            assert!(f.contains("&\" case. Checks: \"&"), "{t} {tab}: {f}");
        }
    }
}

#[test]
fn an_error_in_the_model_fails_the_checks_instead_of_passing_as_not_applicable() {
    for t in ["KO", "F", "JPM"] {
        let m = common::build(t, 50.0);
        let mut b = open(&m, &m.start);
        let shown = b.worksheet_range("Summary").unwrap();
        let formulas = b.worksheet_formula("Summary").unwrap();
        let at = |label: &str| shown.used_cells().find(|(_, _, x)| x.to_string() == label).unwrap().0 as u32;
        let (first, last) = (at("Does the model add up?") + 1, at("Together, as every tab shows it"));
        assert_eq!(shown.get_value((first, 0)).unwrap().to_string(), "The value per share is a number");
        assert!(formulas.get_value((first, 1)).unwrap().starts_with("IF(ISNUMBER(Value!"));
        for row in first + 1..last {
            let f = formulas.get_value((row, 1)).unwrap();
            if f.contains("Sources!") {
                continue; // counted there, cell by cell
            }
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
        let xml = tab(&m, "Value");
        let inputs: Vec<&str> = xml.split("t=\"dataTable\"").skip(1).flat_map(|x| x.split("/>").next().unwrap().split(['"', ' ']).skip_while(|w| !w.starts_with("r1="))).filter(|w| w.starts_with(char::is_uppercase)).collect();
        assert_eq!(inputs.iter().collect::<HashSet<_>>().len(), 3, "{t}: {inputs:?}");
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
    let xml = tab(&m, "Value");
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

/// Every case in one workbook, with the one at `live` on show.
fn open_cases(m: &CompanyModel, cases: &[Case], live: usize) -> Book {
    open_workbook_from_rs(Cursor::new(m.workbook(cases, live).unwrap())).unwrap()
}

fn row_of(b: &mut Book, tab: &str, label: &str) -> u32 {
    let r = b.worksheet_range(tab).unwrap();
    (0..=r.end().unwrap().0).find(|&i| r.get_value((i, 0)).is_some_and(|x| x.to_string() == label)).unwrap_or_else(|| panic!("no line {label} on {tab}"))
}

fn number(b: &mut Book, tab: &str, at: (u32, u32)) -> f64 {
    match b.worksheet_range(tab).unwrap().get_value(at) {
        Some(Data::Float(x)) => *x,
        Some(Data::Error(_)) => f64::NAN,
        x => panic!("{tab} {at:?} holds {x:?}"),
    }
}

fn same(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * b.abs().max(1e-6) || a.is_nan() && b.is_nan()
}

#[test]
fn one_cell_chooses_the_case_that_every_tab_shows() {
    let m = full("KO", &["NUE"], "DAL");
    let cases = m.cases(&m.start);
    for (live, case) in cases.iter().enumerate() {
        let mut b = open_cases(&m, &cases, live);
        for tab in b.sheet_names() {
            assert_eq!(b.worksheet_range(&tab).unwrap().get_value((2, 0)).unwrap().to_string(), format!("{} case. Checks: all pass. Questions: {}", case.name, m.questions(&case.state).len()), "{tab}");
        }
        let at = row_of(&mut b, "Summary", "Case to show, by its number");
        assert_eq!(number(&mut b, "Summary", (at, 1)), (live + 1) as f64);
        // The Cases tab follows it, and what was typed on it before is a link now.
        let there = row_of(&mut b, "Cases", "Case to show");
        assert_eq!(number(&mut b, "Cases", (there, 1)), (live + 1) as f64);
        assert_eq!(b.worksheet_formula("Cases").unwrap().get_value((there, 1)).unwrap(), &format!("Summary!B{}", at + 1));
        // Beside the choice stands every case, with its value.
        for (i, c) in (0..).zip(&cases) {
            assert_eq!(b.worksheet_range("Summary").unwrap().get_value((at, 3 + i)).unwrap().to_string(), format!("{}  {}", i + 1, c.name));
            assert!(same(number(&mut b, "Summary", (at + 1, 3 + i)), m.model.get(&c.state, m.keys.value)), "{}", c.name);
        }
        for (key, _, place) in places(&mut b) {
            let (tab, at) = spot(&place);
            let x = m.model.find(&key).unwrap();
            if m.model.cell(x).unit != Unit::Date {
                let (got, want) = (number(&mut b, &tab, at), held(&m, &key, m.model.get(&case.state, x)));
                assert!(same(got, want), "{} {key} at {place}: {got} for {want}", case.name);
            }
            // Only the summary, the cases and the levers are looked at, which keeps this short.
            if tab == "Forecast" {
                break;
            }
        }
        let text: Vec<String> = b.worksheet_range("Summary").unwrap().used_cells().map(|(_, _, x)| x.to_string()).collect();
        assert!(!text.iter().any(|x| x.contains("changed in the app")), "a case is not a change");
    }
    // A choice from a list, not a number to type.
    assert!(tab(&m, "Summary").contains("<formula1>\"1,2,3,4\"</formula1>"));
    assert!(!tab(&m, "Cases").contains("<formula1>\"1,2,3,4\"</formula1>"), "one place to choose, not two");
}

#[test]
fn what_differs_between_cases_is_typed_on_the_cases_tab_and_linked_from_its_home() {
    for (t, price) in [("KO", 93.59), ("JPM", 300.0)] {
        let m = common::build(t, price);
        let cases = m.cases(&m.start);
        let mut b = open_cases(&m, &cases, 2);
        let all = places(&mut b);
        for key in cases.iter().flat_map(|c| c.own.keys()).map(|&c| m.model.cell(c).key.clone()).collect::<HashSet<_>>() {
            let place = &all.iter().find(|x| x.0 == key).unwrap().2;
            let (tab, at) = spot(place);
            let link = b.worksheet_formula(&tab).unwrap().get_value(at).unwrap().clone();
            let (cases_tab, live) = spot(&link);
            assert_eq!(cases_tab, "Cases", "{t} {key}: {link}");
            assert!(b.worksheet_formula("Cases").unwrap().get_value(live).unwrap().starts_with("INDEX("), "{key}");
            let id = m.model.find(&key).unwrap();
            // Side by side for one figure, one under another for a line by year.
            let typed: Vec<f64> = (0..4).map(|i| number(&mut b, "Cases", if m.model.cell(id).period.is_none() { (live.0, 2 + i) } else { (live.0 + 1 + i, live.1) })).collect();
            let want: Vec<f64> = cases.iter().map(|c| m.model.get(&c.state, id)).collect();
            assert!(typed.iter().zip(&want).all(|(a, b)| same(*a, *b)), "{t} {key}: {typed:?} for {want:?}");
        }
        let text: Vec<String> = b.worksheet_range("Cases").unwrap().used_cells().map(|(_, _, x)| x.to_string()).collect();
        assert!(cases.iter().all(|c| text.contains(&c.about)), "{t}: every case says where it comes from");
    }
}

#[test]
fn all_cases_are_compared_at_once_whichever_is_on_show() {
    let m = full("KO", &["NUE"], "DAL");
    let mut cases = m.cases(&m.start);
    // One of the user's own, with a change to a year and to a figure no other case moves.
    let mut mine = Case { name: "Mine".into(), about: "Started as a copy of Upside".into(), ..cases[1].clone() };
    let edits = [(m.model.find("GrowthRate.FY28E").unwrap(), 0.07), (m.model.find("OfferPremium").unwrap(), 0.2)];
    m.model.set(&mut mine.state, &edits);
    mine.own.extend(edits);
    cases.push(mine);
    let mut b = open_cases(&m, &cases, 4);
    let first = row_of(&mut b, "Cases", "The cases compared");
    let names: Vec<String> = (2..7).map(|c| b.worksheet_range("Cases").unwrap().get_value((first, c)).unwrap().to_string()).collect();
    assert_eq!(names, ["Base", "Upside", "Downside", "Stress", "Mine"]);
    for (i, c) in (0..).zip(m.compared()) {
        let row = first + 2 + i;
        let key = &m.model.cell(c).key;
        assert!(same(number(&mut b, "Cases", (row, 1)), held(&m, key, m.model.get(&cases[4].state, c))), "{key}");
        for (j, case) in (2..).zip(&cases) {
            assert!(same(number(&mut b, "Cases", (row, j)), held(&m, key, m.model.get(&case.state, c))), "{key} in {}", case.name);
        }
    }
    // Every year of a line that a case changes is by case, so the line keeps one formula.
    let all = places(&mut b);
    for y in &m.forecast_labels {
        let (tab, at) = spot(&all.iter().find(|x| x.0 == format!("GrowthRate.{y}")).unwrap().2);
        assert!(b.worksheet_formula(&tab).unwrap().get_value(at).unwrap().starts_with("Cases!"), "{y}");
    }
}

#[test]
fn a_change_made_to_a_case_in_the_app_is_marked_on_the_cases_tab() {
    let m = common::build("KO", 93.59);
    let mut cases = m.cases(&m.start);
    let was = m.model.get(&cases[1].state, m.keys.growth_shift);
    m.model.set(&mut cases[1].state, &[(m.keys.growth_shift, 0.04)]);
    cases[1].own.insert(m.keys.growth_shift, 0.04);
    let mut b = open_cases(&m, &cases, 0);
    let text = |b: &mut Book, tab: &str| b.worksheet_range(tab).unwrap().used_cells().map(|(_, _, x)| x.to_string()).collect::<Vec<_>>();
    assert!(text(&mut b, "Cases").contains(&format!("changed in the app: Upside was {:.1}%", 100.0 * was)));
    assert!(text(&mut b, "Summary").iter().any(|x| x.starts_with("1 figure was changed in the app: ") && x.contains("Upside")));
}

#[test]
fn every_table_of_the_app_is_a_live_table_on_its_tab() {
    let m = full("KO", &["NUE"], "DAL");
    let cases = m.cases(&m.start);
    let s = &cases[1].state;
    let mut b = open_cases(&m, &cases, 1);
    for g in m.grids() {
        let name = m.sheets.iter().find(|x| x.id == g.sheet).unwrap().title;
        let r = b.worksheet_range(name).unwrap();
        let (row, col, _) = r.used_cells().find(|(_, _, x)| x.to_string() == g.title).unwrap_or_else(|| panic!("no {} on {name}", g.title));
        let (row, col) = (row as u32, col as u32);
        for (i, line) in m.table(s, &g).iter().enumerate() {
            let millions = matches!(m.model.cell(g.shows(i)).unit, Unit::Money | Unit::Shares);
            for (j, want) in line.iter().map(|x| if millions { x / 1e6 } else { *x }).enumerate() {
                let got = number(&mut b, name, (row + 3 + i as u32, col + 1 + j as u32));
                assert!(same(got, want), "{} [{i}][{j}]: {got} for {want}", g.title);
            }
        }
        // The corner, or the left of a line by year, is the figure as it stands.
        let f = b.worksheet_formula(name).unwrap();
        let left = f.get_value((row + if matches!(g.down, Down::Lever(_)) { 2 } else { 7 }, col)).unwrap();
        assert!(left.trim_start_matches(char::is_alphabetic).chars().all(|c| c.is_ascii_digit()), "{}: {left}", g.title);
    }
    for (id, n) in [(SheetId::Value, 2), (SheetId::Buyout, 6), (SheetId::Merger, 6)] {
        let name = m.sheets.iter().find(|x| x.id == id).unwrap().title;
        assert_eq!(tab(&m, name).matches("t=\"dataTable\"").count(), n, "{name}");
    }
    assert_eq!(tab(&m, "Cases").matches("t=\"dataTable\"").count(), 1);
}

/// The free cash flow is built where it is discounted, and the peers' betas stand with the cost of capital.
#[test]
fn a_discounted_cash_flow_is_on_one_page() {
    let m = full("KO", &["HD", "DAL", "NUE"], "HD");
    let mut b = open(&m, &m.start);
    let mut names = |tab: &str| -> Vec<String> {
        let r = b.worksheet_range(tab).unwrap();
        r.used_cells().filter(|x| x.1 == 0).map(|x| x.2.to_string()).collect()
    };
    let value = names("Value");
    let steps = ["EBITDA", "Less depreciation & amortization", "Operating income", "Less tax on operating income", "Operating income after tax", "Depreciation & amortization", "Capital expenditure", "Working capital & other", "Free cash flow to all investors", "Worth today of one dollar", "Present value"];
    let from = value.iter().rposition(|x| x == "EBITDA").unwrap();
    let mut at = from;
    for want in steps {
        at += value[at..].iter().position(|x| x == want).unwrap_or_else(|| panic!("no {want} after {at} in {value:?}"));
    }
    assert!(at < from + 18, "not one page");
    assert!(!names("Forecast").iter().any(|x| x == "Free cash flow to all investors"));
    let capital = names("Capital");
    assert!(["Risk", "Median"].iter().all(|x| capital.iter().any(|y| y == x)) && capital.iter().any(|x| x.starts_with("HD ")), "{capital:?}");
    assert!(!names("Peers").iter().any(|x| x == "Risk"));
}

#[test]
fn the_summary_draws_every_method_against_the_price() {
    let mut bank = common::build("JPM", 300.0);
    bank.book.ticker = "JPM".into();
    for (m, rows) in [(full("KO", &["NUE", "DAL", "HD"], "DAL"), 7), (bank, 2)] {
        let mut b = open(&m, &m.start);
        let price = m.model.get(&m.start, m.keys.price);
        let r = b.worksheet_range("Summary").unwrap();
        let top = r.used_cells().find(|(_, _, x)| x.to_string().starts_with("What a share is worth, by method.")).unwrap().0 as u32 + 2;
        let get = |row: u32, col: u32| if let Some(Data::Float(x)) = r.get_value((row, col)) { Some(*x) } else { None };
        let mut n = 0;
        while get(top + n, 14).is_some() && r.get_value((top + n, 0)).is_some_and(|x| !x.to_string().is_empty()) {
            let row = top + n;
            let drawn: Vec<f64> = (14..20).map(|c| get(row, c).unwrap()).collect();
            let (low, high) = (get(row, 1), get(row, 3));
            match low.zip(high) {
                // From the low end, both parts of the bar end at the high one.
                Some((low, high)) => {
                    assert!(low <= high && same(drawn[0], low) && same(drawn[0] + drawn[3] + drawn[4], high), "{drawn:?}");
                    assert!(same(drawn[2], get(row, 2).unwrap_or(high)), "{drawn:?}");
                }
                None => assert_eq!(&drawn[..5], &[price, price, get(row, 2).unwrap_or(price), 0.0, 0.0]),
            }
            n += 1;
        }
        assert!(n >= rows, "{}: {n} methods", m.ticker);
        // The line runs from the bottom to the top, at the price.
        assert_eq!([get(top + n, 14), get(top + n + 1, 14), get(top + n, 19), get(top + n + 1, 19)], [Some(price), Some(price), Some(0.0), Some(f64::from(n))]);
        assert_eq!(get(top, 19), Some(f64::from(n) - 0.5), "the first method is on top");
        let chart = (1..4).map(|n| part(&m, &format!("xl/charts/chart{n}.xml"))).find(|x| x.contains("<c:errBars>")).unwrap();
        assert!(!chart.contains("<a:ln w="), "a thick line with a square end is longer than its figure");
    }
}

#[test]
fn a_deal_on_the_summary_has_sources_that_equal_its_uses() {
    let m = full("KO", &["NUE"], "DAL");
    let mut b = open(&m, &m.start);
    let r = b.worksheet_range("Summary").unwrap();
    let sum = |title: &str, col: u32, figure: u32| {
        let top = r.used_cells().find(|(_, _, x)| x.to_string() == title).unwrap().0 as u32;
        let lines: Vec<f64> = (top + 1..).map_while(|row| if let Some(Data::Float(x)) = r.get_value((row, figure)) { r.get_value((row, col)).map(|_| *x) } else { None }).collect();
        let (total, parts) = lines.split_last().unwrap();
        assert!((parts.iter().sum::<f64>() - total).abs() < 1e-6, "{title}: {lines:?}");
        (top, *total)
    };
    for title in ["Buyout: paid with", "Merger: paid with"] {
        let (top, sources) = sum(title, 0, 1);
        let uses = (top + 1..).map_while(|row| if let Some(Data::Float(x)) = r.get_value((row, 6)) { Some(*x) } else { None }).last().unwrap();
        assert!((sources - uses).abs() < 1e-6, "{title}: {sources} and {uses}");
    }
}

/// The names of the tabs, each as it is in the file, and the file's list of them.
fn all_tabs(m: &CompanyModel) -> (Vec<(String, String)>, String) {
    let bytes = m.to_xlsx(&m.start).unwrap();
    let names = open_workbook_from_rs::<Xlsx<_>, _>(Cursor::new(bytes.clone())).unwrap().sheet_names();
    let mut z = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut read = |name: &str| {
        let mut s = String::new();
        z.by_name(name).unwrap().read_to_string(&mut s).unwrap();
        s
    };
    let tabs = (1..).zip(names).map(|(i, n)| (n, read(&format!("xl/worksheets/sheet{i}.xml")))).collect();
    (tabs, read("xl/workbook.xml"))
}

#[test]
fn every_tab_leads_to_the_summary_and_back() {
    let m = full("KO", &["NUE"], "DAL");
    let (tabs, _) = all_tabs(&m);
    for (name, xml) in &tabs[1..] {
        assert!(tabs[0].1.contains(&format!("location=\"'{name}'!A1\"")), "no way to {name}");
        assert!(xml.contains("location=\"'Summary'!A1\""), "no way back from {name}");
    }
}

#[test]
fn every_tab_is_set_up_to_print() {
    for m in [full("KO", &["NUE"], "DAL"), common::build("JPM", 300.0)] {
        let (tabs, book) = all_tabs(&m);
        for (i, (name, xml)) in tabs.iter().enumerate() {
            for what in ["Print_Area", "Print_Titles"] {
                assert!(book.contains(&format!("_xlnm.{what}\" localSheetId=\"{i}\"")), "{name} has no {what}");
            }
            let foot = xml.split("<oddFooter>").nth(1).unwrap().split("</oddFooter>").next().unwrap();
            for code in ["&amp;F", "&amp;A", "&amp;P", "&amp;D"] {
                assert!(foot.contains(code), "{name}: {foot}");
            }
            assert!(!xml.contains("hidden=\"1\""), "{name}");
            // Excel ignores breaks where it fits a width.
            assert!(!(xml.contains("<rowBreaks") && xml.contains("fitToPage")), "{name}");
        }
        // The first page of the Summary ends above the list of tabs.
        let list = row_of(&mut open(&m, &m.start), "Summary", "Tabs");
        assert!(tabs[0].1.contains(&format!("<brk id=\"{list}\"")));
        assert_eq!(tabs.iter().find(|t| t.0 == "Forecast").unwrap().1.matches("outlineLevel=\"1\"").count(), 1, "the years behind the forecast fold as one");
    }
}

#[test]
fn a_dollar_sign_stands_on_the_first_line_of_money_and_on_totals_only() {
    let m = common::build("KO", 93.59);
    let bytes = m.to_xlsx(&m.start).unwrap();
    let mut z = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut read = |name: &str| {
        let mut s = String::new();
        z.by_name(name).unwrap().read_to_string(&mut s).unwrap();
        s
    };
    let styles = read("xl/styles.xml");
    let formats: std::collections::HashMap<&str, &str> = styles.split("<numFmt numFmtId=\"").skip(1).map(|x| (x.split('"').next().unwrap(), x.split("formatCode=\"").nth(1).unwrap().split('"').next().unwrap())).collect();
    let used: Vec<&str> = styles.split("<cellXfs").nth(1).unwrap().split("<xf numFmtId=\"").skip(1).map(|x| x.split('"').next().unwrap()).collect();
    let mut b = open(&m, &m.start);
    let i = b.sheet_names().iter().position(|n| n == "Forecast").unwrap();
    let xml = read(&format!("xl/worksheets/sheet{}.xml", i + 1));
    let mut dollar = |label: &str| {
        let cell = xml.split(&format!("<c r=\"F{}\" s=\"", row_of(&mut b, "Forecast", label) + 1)).nth(1).unwrap();
        formats[used[cell.split('"').next().unwrap().parse::<usize>().unwrap()]].starts_with("$#,##0_)")
    };
    for (label, want) in [("Revenue", true), ("Cost of revenue", false), ("Operating income", true), ("Interest expense", false), ("Net income", true), ("Total assets", true), ("Inventory", false)] {
        assert_eq!(dollar(label), want, "{label}");
    }
}
