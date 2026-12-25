//! Drives the whole app with key presses against an in-memory terminal.
#[path = "../../models/tests/common/mod.rs"]
mod common;

use std::sync::Arc;

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use tieout_data::Statements;
use tieout_models::{Book, CompanyModel, Options, Party, Returned, SheetId};
use tieout_tui::{App, Failure, Opened, Plan, Settings, Source, Subject};

struct Fixtures;
impl Source for Fixtures {
    fn open(&self, query: &str) -> Result<Opened, Failure> {
        match query {
            "NOPE" => return Err(Failure::Other("SEC has no company with that ticker".into())),
            "ZZZ" => return Err(Failure::NeedsContact),
            "ko.xlsx" => return Ok(reopened()),
            _ => {}
        }
        let c = match query {
            "YOUNG" => common::company("KO").as_of("2011-06-30".parse().unwrap()),
            _ => common::company(query),
        };
        let s = Statements::from_company(&c, 10).unwrap();
        let subject = match CompanyModel::build(&c, &s, &common::market(93.59), &Options::default()) {
            Ok(m) => Subject::Valued(m),
            Err(e) => Subject::Filings(Book::filings(&c, &s).unwrap(), e.to_string()),
        };
        Ok(Opened { subject, company: c, statements: s, market: common::market(93.59), origin: "test data".into(), plan: None })
    }
    fn suggest(&self, c: &tieout_data::Company, revenue: f64) -> Vec<String> {
        assert!(revenue > 1e9);
        if c.sic == 2080 { ["NUE", "BAD", "DAL", "HD", "UNP"].map(String::from).to_vec() } else { vec![] }
    }
    fn party(&self, t: &str) -> Result<Party, Failure> {
        match t {
            "BAD" => Err(Failure::Other("BAD could not be reached".into())),
            "BOOM" => panic!("a reader failed"),
            "GAP" => Ok(Party { ticker: "GAP".into(), basic: None, claims: None, ..Party::from_model(&common::build("DAL", 60.0)) }),
            _ => Ok(Party::from_model(&common::build(t, 60.0))),
        }
    }
    fn known(&self) -> Vec<(String, String)> {
        [("KO", "Coca-Cola"), ("HD", "Home Depot"), ("JPM", "JPMorgan Chase")].map(|(a, b)| (a.into(), b.into())).to_vec()
    }
    fn set_contact(&self, _: &str) -> Result<(), String> {
        Ok(())
    }
}

/// A workbook with one peer, a changed base and Upside on show.
fn reopened() -> Opened {
    let company = common::company("KO");
    let statements = Statements::from_company(&company, 10).unwrap();
    let peers = vec![Party::from_model(&common::build("NUE", 60.0))];
    let m = CompanyModel::build(&company, &statements, &common::market(93.59), &Options { peers: peers.clone(), ..Default::default() }).unwrap();
    let mut s = m.start.clone();
    m.model.set(&mut s, &[(m.keys.terminal_growth, 0.031)]);
    let bytes = m.workbook(&m.cases(&s), 1).unwrap();
    let taken = m.take(&Returned::read(&bytes).unwrap());
    assert!(taken.refused.is_empty());
    let plan = Plan { cases: taken.cases, live: taken.live, peers, target: None, said: "1 change read from ko.xlsx".into() };
    Opened { subject: Subject::Valued(m), company, statements, market: common::market(93.59), origin: "test data".into(), plan: Some(plan) }
}

struct Rig {
    app: App,
    term: Terminal<TestBackend>,
    dir: std::path::PathBuf,
}
impl Rig {
    fn new(w: u16, h: u16, ticker: Option<&str>) -> Rig {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!("tieout-ui-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&dir).unwrap();
        let mut app = App::new(Arc::new(Fixtures), Settings { motion: false, export_dir: dir.clone(), ..Settings::plain() });
        if let Some(t) = ticker {
            app.open(t);
            app.finish_loading();
        }
        Rig { app, term: Terminal::new(TestBackend::new(w, h)).unwrap(), dir }
    }
    fn key(&mut self, k: KeyCode) -> &mut Self {
        self.app.on_key(KeyEvent::new(k, KeyModifiers::NONE));
        self.app.finish_loading();
        self
    }
    fn keys(&mut self, s: &str) -> &mut Self {
        for c in s.chars() {
            self.key(if c == '\n' { KeyCode::Enter } else { KeyCode::Char(c) });
        }
        self
    }
    fn screen(&mut self) -> String {
        self.term.draw(|f| self.app.draw(f)).unwrap();
        let b = self.term.backend().buffer();
        let w = b.area.width as usize;
        b.content.chunks(w.max(1)).map(|r| r.iter().map(|c| c.symbol()).collect::<String>().trim_end().to_string()).collect::<Vec<_>>().join("\n")
    }
    fn value(&self) -> f64 {
        self.app.value_per_share().unwrap()
    }
}

#[test]
fn opens_on_the_value_screen() {
    let mut r = Rig::new(140, 40, Some("KO"));
    let s = r.screen();
    for want in ["COCA COLA", "value per share", "Terminal growth", "Discount rate", "Enterprise value", "4 Value", "? help"] {
        assert!(s.to_lowercase().contains(&want.to_lowercase()), "no {want:?} in\n{s}");
    }
    assert!(s.contains('█'), "no block digits");
}

#[test]
fn nudge_changes_the_value_and_undo_restores_it_exactly() {
    let mut r = Rig::new(140, 40, Some("KO"));
    let before = r.value();
    assert!(r.app.select("TerminalGrowth"));
    r.key(KeyCode::Right);
    assert!(r.value() > before);
    r.key(KeyCode::Left).key(KeyCode::Left);
    assert!(r.value() < before);
    r.keys("uuu");
    assert_eq!(r.value(), before);
    r.keys("U");
    assert!(r.value() > before);
}

#[test]
fn a_switch_is_one_or_zero_whatever_is_pressed_or_typed() {
    let mut r = Rig::new(140, 40, Some("KO"));
    r.keys("3");
    assert!(r.app.select("AverageInterest"));
    for (k, want) in [(KeyCode::Right, 1.0), (KeyCode::Left, 0.0), (KeyCode::Left, 0.0), (KeyCode::Right, 1.0)] {
        r.key(k);
        assert_eq!(r.app.figure("AverageInterest"), Some(want));
    }
    r.keys("e5\n");
    assert_eq!(r.app.figure("AverageInterest"), Some(1.0));
    assert!(r.screen().contains("1 or 0"));
    r.key(KeyCode::Esc);
    r.keys("e0\n");
    assert_eq!(r.app.figure("AverageInterest"), Some(0.0));
}

#[test]
fn typed_edit_takes_a_percentage_and_rejects_words() {
    let mut r = Rig::new(140, 40, Some("KO"));
    r.app.select("TerminalGrowth");
    r.keys("e3%\n");
    assert!((r.app.figure("TerminalGrowth").unwrap() - 0.03).abs() < 1e-15);
    let v = r.value();
    r.keys("eabc\n");
    assert!(r.screen().contains("is not a number"));
    r.key(KeyCode::Esc);
    assert_eq!(r.value(), v);
    // Growth at or above the discount rate is an error, never a figure.
    r.keys("e9\n");
    assert!(r.value().is_nan());
    assert!(r.screen().contains("must stay below"), "{}", r.screen());
}

#[test]
fn trace_walks_down_to_the_filing() {
    let mut r = Rig::new(140, 40, Some("KO"));
    r.app.select("EnterpriseValue");
    r.key(KeyCode::Enter);
    let s = r.screen();
    assert!(s.contains("Forecast cash flows") && s.contains("Terminal value today"), "{s}");
    r.key(KeyCode::Esc);
    r.keys("1");
    assert!(r.app.select("Revenue.FY25"));
    r.key(KeyCode::Enter);
    let s = r.screen();
    let accn = s.split_whitespace().any(|w| w.len() == 20 && w.matches('-').count() == 2);
    assert!(accn && s.contains("10-K"), "{s}");
    // Walking down from a ratio and back up again.
    r.key(KeyCode::Esc);
    r.app.select("OperatingMargin.FY25");
    r.key(KeyCode::Enter).key(KeyCode::Enter);
    assert!(r.screen().contains("10-K"), "{}", r.screen());
    r.key(KeyCode::Backspace);
    assert!(r.screen().contains("Operating income ÷ Revenue"), "{}", r.screen());
}

#[test]
fn a_published_weight_is_not_called_a_filed_figure() {
    let mut r = Rig::new(140, 40, Some("KO"));
    r.keys("7");
    assert!(r.app.select("AltmanZ"));
    r.key(KeyCode::Enter);
    let s = r.screen();
    assert!(s.contains("given") && !s.contains("filed "), "{s}");
}

#[test]
fn every_screen_draws_at_both_sizes_and_moves_without_trouble() {
    for (w, h) in [(100, 30), (140, 40), (220, 70)] {
        for t in ["KO", "JPM", "F"] {
            let mut r = Rig::new(w, h, Some(t));
            for k in "12345678".chars() {
                r.key(KeyCode::Char(k));
                for m in [KeyCode::Down, KeyCode::PageDown, KeyCode::End, KeyCode::Right, KeyCode::Right, KeyCode::Up, KeyCode::Home, KeyCode::Tab, KeyCode::Left] {
                    r.key(m);
                    r.screen();
                }
                for m in ["?", "v", "/"] {
                    r.keys(m);
                    r.screen();
                    r.key(KeyCode::Esc);
                }
                r.key(KeyCode::Enter);
                r.screen();
                r.key(KeyCode::Esc);
            }
        }
    }
}

#[test]
fn small_terminal_gets_a_message_and_recovers() {
    let mut r = Rig::new(80, 20, Some("KO"));
    let s = r.screen();
    assert!(s.contains("100") && s.contains("30"), "{s}");
    for (w, h) in [(1, 1), (5, 2), (99, 40), (140, 29), (0, 0)] {
        r.term = Terminal::new(TestBackend::new(w, h)).unwrap();
        r.screen();
        r.key(KeyCode::Down);
    }
    r.term = Terminal::new(TestBackend::new(140, 40)).unwrap();
    assert!(r.screen().contains("value per share"));
}

#[test]
fn command_bar_goes_to_companies_screens_and_lines() {
    let mut r = Rig::new(140, 40, Some("KO"));
    r.keys("/capital\n");
    assert_eq!(r.app.sheet(), SheetId::Capital);
    r.keys("/inventory days\n");
    assert_eq!(r.app.selected_label().unwrap(), "Inventory days");
    r.keys("/hd\n");
    assert!(r.screen().to_uppercase().contains("HOME DEPOT"));
    let v = r.value();
    r.keys("/NOPE\n");
    let s = r.screen();
    assert!(s.contains("SEC has no company with that ticker"), "{s}");
    assert_eq!(r.value(), v, "a failed lookup must not lose the open company");
}

#[test]
fn asks_for_contact_before_a_ticker_lookup() {
    let mut r = Rig::new(140, 40, None);
    assert!(r.screen().contains("Coca-Cola"));
    r.keys("/ZZZ\n");
    let s = r.screen();
    assert!(s.contains("sec.gov") && s.contains("only"), "{s}");
    r.key(KeyCode::Esc);
    assert!(r.screen().contains("Coca-Cola"));
}

#[test]
fn a_bank_opens_on_its_own_value_and_offers_only_its_own_screens() {
    let mut r = Rig::new(140, 40, Some("JPM"));
    let s = r.screen();
    assert_eq!(r.app.sheet(), SheetId::Value);
    assert!(s.contains("Excess returns, forecast years") && !s.contains("Enterprise value"), "{s}");
    assert!(!s.contains("Buyout") && !s.contains("Merger"), "{s}");
    r.keys("6");
    assert_eq!(r.app.sheet(), SheetId::Value);
    let before = r.value();
    r.app.select("CapitalShift");
    r.key(KeyCode::Right);
    assert!(r.value() != before);
}

#[test]
fn a_trust_shows_filings_and_says_why_there_is_no_value() {
    let mut r = Rig::new(140, 40, Some("O"));
    let s = r.screen();
    assert_eq!(r.app.sheet(), SheetId::Filings);
    assert!(s.contains("Total assets") && !s.contains("4 Value"), "{s}");
}

#[test]
fn cases_inherit_from_base_and_compare_side_by_side() {
    let mut r = Rig::new(140, 40, Some("KO"));
    let base = r.value();
    r.keys("c");
    let up = r.value();
    assert!(up > base);
    r.keys("c");
    let down = r.value();
    assert!(down < base);
    r.keys("c");
    assert!(r.value() < down);
    r.keys("c");
    assert_eq!(r.value(), base);
    // A base edit reaches the other cases.
    r.app.select("TerminalGrowth");
    r.key(KeyCode::Right);
    r.keys("c");
    assert!(r.value() > up);
    r.keys("nMine\n");
    let s = r.screen();
    assert!(s.contains("Mine"), "{s}");
    r.keys("v");
    let s = r.screen();
    assert!(["Base", "Upside", "Downside", "Stress", "Mine"].iter().all(|c| s.contains(c)), "{s}");
    assert!(s.contains("Started as a copy of Upside"), "{s}");
    let s = r.keys("cccc").screen();
    assert!(s.contains("a downturn in FY27E that fades over three years"), "{s}");
    assert!(["yearly return", "Earnings per share FY27E", "Net debt ÷ EBITDA FY27E", "Net debt ÷ EBITDA FY30E"].iter().all(|l| s.contains(l)), "{s}");
}

#[test]
fn forecast_edits_fill_right_and_reset() {
    let mut r = Rig::new(140, 40, Some("KO"));
    r.keys("2");
    r.app.select("GrowthRate.FY27E");
    r.keys("e7\n");
    assert_eq!(r.app.figure("GrowthRate.FY27E").unwrap(), 0.07);
    assert_ne!(r.app.figure("GrowthRate.FY28E").unwrap(), 0.07);
    r.keys("f");
    assert_eq!(r.app.figure("GrowthRate.FY30E").unwrap(), 0.07);
    let filled = r.value();
    r.keys("r");
    assert_ne!(r.app.figure("GrowthRate.FY27E").unwrap(), 0.07);
    r.keys("u");
    assert_eq!(r.value(), filled);
    // Actual results cannot be edited, and the app says so.
    r.app.select("Revenue.FY25");
    r.keys("e");
    assert!(r.screen().contains("filed"), "{}", r.screen());
}

#[test]
fn missing_figure_is_named_and_can_be_typed() {
    let mut r = Rig::new(140, 40, Some("F"));
    assert!(r.value().is_nan());
    let s = r.screen();
    assert!(s.contains("Debt") && s.contains("n/a"), "{s}");
    r.app.select("Debt");
    r.keys("e150bn\n");
    assert_eq!(r.app.figure("Debt").unwrap(), 150e9);
    assert!(r.value().is_finite());
}

#[test]
fn export_writes_a_workbook_and_never_overwrites() {
    let mut r = Rig::new(140, 40, Some("KO"));
    r.keys("xx");
    let files: Vec<_> = std::fs::read_dir(&r.dir).unwrap().map(|f| f.unwrap().file_name().into_string().unwrap()).collect();
    assert_eq!(files.len(), 2, "{files:?}");
    assert!(files.iter().all(|f| f.starts_with("KO") && f.ends_with(".xlsx")));
    assert!(r.screen().contains(".xlsx"));
}

#[test]
fn a_workbook_holds_every_case_and_opens_on_the_one_on_screen() {
    use calamine::{Data, DataType, Reader, Xlsx, open_workbook};
    let mut r = Rig::new(140, 40, Some("KO"));
    // A name that Excel could take for a formula is still a name.
    r.keys("4ccn=Mine \"A\"\n");
    r.app.select("GrowthShift");
    r.keys("e7\n");
    let value = r.value();
    r.keys("x");
    let file = std::fs::read_dir(&r.dir).unwrap().map(|f| f.unwrap().path()).find(|p| p.extension().is_some_and(|e| e == "xlsx")).unwrap();
    let mut book: Xlsx<_> = open_workbook(file).unwrap();
    let cases = book.worksheet_range("Cases").unwrap();
    let text = |r: u32, c: u32| cases.get_value((r, c)).unwrap_or(&Data::Empty).to_string();
    let heads: Vec<_> = (2..=6).map(|c| text(8, c)).collect();
    assert_eq!(heads, ["Base", "Upside", "Downside", "Stress", "=Mine \"A\""]);
    assert_eq!((text(4, 1), text(6, 1)), ("5".into(), heads[4].clone()));
    assert!(text(2, 0).starts_with("=Mine \"A\" case. Checks: all pass"), "{}", text(2, 0));
    for c in [1, 6] {
        let x = cases.get_value((10, c)).unwrap().as_f64().unwrap();
        assert!((x / value - 1.0).abs() < 1e-9, "{x} is not {value}");
    }
}

#[test]
fn quits_on_q_and_ctrl_c_only() {
    let mut r = Rig::new(140, 40, Some("KO"));
    r.keys("/q");
    assert!(!r.app.finished(), "q typed into the command bar is a letter");
    r.key(KeyCode::Esc).keys("q");
    assert!(r.app.finished());
    // On the opening screen a letter starts a ticker, and QCOM starts with q.
    let mut r = Rig::new(140, 40, None);
    r.keys("q");
    assert!(!r.app.finished() && r.screen().contains("ctrl-c quit"));
    let mut r = Rig::new(140, 40, Some("KO"));
    r.keys("/");
    r.app.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
    assert!(r.app.finished());
}

/// The panel on top of the screen, as (first row, last row).
fn panel(s: &str) -> (usize, usize) {
    let at = |c: char| s.lines().position(|l| l.contains(c)).unwrap_or_else(|| panic!("no {c} in\n{s}"));
    (at('┌'), at('└'))
}

#[test]
fn check_results_and_year_headings_have_their_own_lines() {
    for (w, h) in [(100, 30), (140, 40)] {
        let mut r = Rig::new(w, h, Some("KO"));
        r.keys("1");
        let s = r.screen();
        let checks = s.lines().find(|l| l.contains("✓ cash flow")).unwrap_or_else(|| panic!("no checks in\n{s}"));
        assert!(checks.contains("change in cash") && checks.contains("earnings per share"), "{checks}");
        assert!(!checks.contains("FY"), "{checks}");
        assert!(s.lines().any(|l| l.contains("FY24") && l.contains("FY25") && !l.contains("10-K")), "{s}");
    }
}

#[test]
fn footer_offers_only_keys_that_do_something() {
    let mut r = Rig::new(140, 40, Some("KO"));
    for key in ["1", "2", "3", "4"] {
        let mut small = Rig::new(100, 30, Some("KO"));
        let s = small.keys(key).screen();
        assert!(s.lines().last().unwrap().ends_with("? help"), "{}", s.lines().last().unwrap());
    }
    for (key, editable) in [("1", false), ("2", true), ("3", true), ("4", true)] {
        r.keys(key);
        let s = r.screen();
        assert_eq!(s.lines().last().unwrap().contains("nudge"), editable, "screen {key}: {}", s.lines().last().unwrap());
    }
}

#[test]
fn labels_are_whole_when_there_is_room() {
    let mut r = Rig::new(140, 40, Some("KO"));
    for key in ["4", "3"] {
        let s = r.keys(key).screen();
        let want: &[&str] = match key {
            "4" => &["Exit multiple, change from today", "Multiple implied by growth method", "Value per share, multiple method", "Return on new investment "],
            _ => &["Industry beta, at this leverage "],
        };
        for label in want {
            assert!(s.contains(label), "{label:?} is cut in\n{s}");
        }
    }
}

#[test]
fn panels_are_no_taller_than_their_contents() {
    let mut r = Rig::new(140, 40, Some("KO"));
    r.app.select("TerminalGrowth");
    r.key(KeyCode::Enter);
    let (a, b) = panel(&r.screen());
    assert!(b - a < 14, "{}", r.screen());
    let s = r.key(KeyCode::Esc).keys("v").screen();
    let (a, b) = panel(&s);
    let empty = s.lines().skip(a + 1).take(b - a - 1).filter(|l| l.chars().skip_while(|c| *c != '│').all(|c| c == '│' || c == ' ')).count();
    assert!(empty <= 4, "{empty}\n{s}");
}

#[test]
fn figures_never_overflow_their_columns() {
    for t in ["KO", "JPM", "WMT", "HCA"] {
        for (w, h) in [(100, 30), (140, 40)] {
            let mut r = Rig::new(w, h, Some(t));
            for key in ["1", "2", "3", "4"] {
                let s = r.keys(key).screen();
                assert!(!s.contains("##"), "{t} screen {key} at {w}×{h}\n{s}");
            }
        }
    }
}

#[test]
fn sensitivity_shows_in_the_smallest_window() {
    let s = Rig::new(100, 30, Some("KO")).screen();
    assert!(!s.contains("Shown once") && s.lines().any(|l| l.contains("Discount rate ") && l.contains('▒')), "{s}");
}

#[test]
fn says_nothing_about_the_price_when_there_is_no_value() {
    // Ford's debt cannot be read from its filing.
    let s = Rig::new(140, 40, Some("F")).screen();
    assert!(s.contains("n/a") || s.contains("Debt"));
    assert!(!s.contains("sensible range"), "{s}");
}

#[test]
fn notes_are_announced_beside_the_headline() {
    for (w, h) in [(100, 30), (140, 40)] {
        let mut r = Rig::new(w, h, Some("XOM"));
        for key in ["1", "2", "3", "4"] {
            let s = r.keys(key).screen();
            assert!(s.lines().next().unwrap().contains("notes: i"), "screen {key}\n{s}");
        }
    }
}

#[test]
fn keys_do_nothing_unseen_in_a_window_that_is_too_small() {
    let mut r = Rig::new(60, 20, Some("KO"));
    r.screen();
    let v = r.value();
    r.app.select("TerminalGrowth");
    r.key(KeyCode::Right);
    assert_eq!(r.value(), v);
    let mut r = Rig::new(60, 20, None);
    r.screen();
    assert!(!r.app.finished());
    r.keys("q");
    assert!(r.app.finished(), "the message says q quits");
}

#[test]
fn sensitivity_labels_are_whole_in_the_smallest_window() {
    let s = Rig::new(100, 30, Some("KO")).screen();
    assert!(!s.contains('…'), "{s}");
}

// --- Deals --------------------------------------------------------------------------------

#[test]
fn peers_load_on_the_first_visit_and_a_failure_is_named() {
    let mut r = Rig::new(140, 40, Some("KO"));
    assert!(r.app.figure("StatMedian.EvEbitda").is_none(), "nothing is read before it is needed");
    let s = r.keys("5").screen();
    for want in ["NUE", "DAL", "HD", "UNP", "Median", "BAD could not be reached", "against growth"] {
        assert!(s.to_lowercase().contains(&want.to_lowercase()), "no {want:?} in\n{s}");
    }
    assert!(!s.contains("##"), "a figure does not fit:\n{s}");
    assert!(s.contains("THIS COMPANY") && s.contains("› KO"), "it opens at the top:\n{s}");
    assert!(r.app.figure("CompsMid.EvEbitdaAhead").unwrap().is_finite());
    // The largest one smaller than the company is the first to be bought.
    let s = r.keys("7").screen();
    assert!(s.contains("KO buys HD"), "{s}");
    // Those that could not be read do not hide the result, which says how many it rests on.
    let s = r.keys("5").screen();
    assert!(s.contains("At the median") && s.contains("of 4 peers") && s.contains("BAD could not be reached"), "{s}");
}

#[test]
fn edits_in_every_case_survive_a_change_of_peers() {
    let mut r = Rig::new(140, 40, Some("KO"));
    r.app.select("TerminalGrowth");
    r.keys("e3\n");
    r.keys("c"); // Upside
    r.app.select("GrowthShift");
    r.keys("e4\n");
    r.keys("ccc"); // Base again
    r.app.select("OfferPremium");
    r.keys("e10\n");
    let before = r.value();
    let see = |r: &Rig| ["TerminalGrowth", "GrowthShift", "OfferPremium"].map(|k| r.app.figure(k).unwrap());
    let base = see(&r);
    r.keys("5");
    r.app.select("PeerCap.DAL");
    r.keys("d");
    assert!(r.app.figure("PeerCap.DAL").is_none() && r.app.figure("PeerCap.NUE").is_some());
    assert_eq!((see(&r), r.value()), (base, before));
    r.keys("c");
    assert_eq!(see(&r), [0.03, 0.04, 0.10]);
    r.keys("ccc");
    // Adding it back, by typing.
    r.keys("aNFLX\n");
    assert!(r.app.figure("PeerCap.NFLX").is_some(), "{}", r.screen());
    assert_eq!(see(&r), base);
    // The history still reaches back before the peers came.
    r.keys("uuu");
    assert!((r.app.figure("OfferPremium").unwrap() - 0.30).abs() < 1e-12);
    assert!(r.app.figure("TerminalGrowth").unwrap() < 0.03);
}

#[test]
fn tables_across_two_assumptions_open_on_the_screens_that_have_them() {
    for (w, h) in [(140, 40), (100, 30)] {
        let mut r = Rig::new(w, h, Some("KO"));
        let s = r.keys("4g").screen();
        assert!(s.contains("WHAT IF, BASE CASE") && s.contains("discount rate × terminal growth") && s.contains("discount rate × exit multiple"), "{s}");
        r.key(KeyCode::Esc).keys("6");
        let irr = format!("{:.1}%", 100.0 * r.app.figure("SponsorIrr").unwrap().abs());
        let s = r.keys("g").screen();
        let titles = ["premium × exit multiple", "term loan × exit multiple", "year of sale × exit multiple"];
        let seen = |s: &str| titles.iter().filter(|t| s.contains(**t)).count();
        assert!(s.matches(&irr).count() >= 1 && s.contains("YEARLY RETURN") && s.contains("MONEY MULTIPLE"), "{irr}\n{s}");
        let mut all = s.clone();
        if h == 40 {
            assert_eq!(seen(&s), 3, "{s}");
        } else {
            // A low window shows them in turn.
            all += &r.keys("g").screen();
            assert!(seen(&s) < 3 && seen(&all) == 3, "{all}");
        }
        // However long it is, a return is a percentage. Coca-Cola's first year loses more than a tenth.
        let year = all.lines().find(|l| l.matches("FY27E").count() == 2 && l.contains('×')).unwrap_or_else(|| panic!("no year of sale in\n{all}"));
        assert_eq!(year.split("FY27E").nth(1).unwrap().matches('%').count(), 5, "{year}");
        // Closing them leaves the screen as it was.
        r.key(KeyCode::Esc);
        assert!(!r.screen().contains("WHAT IF"));
        // In a loss case every table follows.
        let s = r.keys("cccg").screen();
        assert!(s.contains("WHAT IF, STRESS CASE"), "{s}");
        let s = r.key(KeyCode::Esc).keys("2g").screen();
        assert!(s.contains("Value, LBO and Merger have tables"), "{s}");
    }
}

#[test]
fn a_premium_moves_the_sponsors_return() {
    let mut r = Rig::new(140, 40, Some("KO"));
    r.keys("6");
    let before = r.app.figure("SponsorIrr").unwrap();
    assert!(r.app.select("OfferPremium"));
    let s = r.key(KeyCode::Right).screen();
    assert!(r.app.figure("SponsorIrr").unwrap() < before);
    assert!(s.contains("yearly return to the sponsor") && s.contains("Term loan"), "{s}");
    // Moving down leaves the list for the years, where the same keys move sideways.
    let was = r.app.figure("OfferPremium");
    r.key(KeyCode::End).key(KeyCode::Left);
    assert_eq!(r.app.figure("OfferPremium"), was);
    // Debt beyond the price is explained, not shown as a return.
    r.app.select("TermTurns");
    let s = r.keys("e60\n").screen();
    assert!(s.contains("puts in nothing"), "{s}");
}

#[test]
fn the_company_to_buy_can_be_changed() {
    let mut r = Rig::new(100, 30, Some("HD"));
    let s = r.keys("7").screen();
    assert!(s.contains("Press a to choose"), "{s}");
    let s = r.keys("aKO\n").screen();
    assert!(s.contains("HD buys KO"), "{s}");
    let s = r.keys("aHD\n").screen();
    assert!(s.contains("is the company that is open"), "{s}");
    let s = r.keys("aBAD\n").screen();
    assert!(s.contains("BAD could not be reached") && r.app.figure("DealEquity").is_some(), "{s}");
    // A reader that fails outright is a message, not a crash.
    let s = r.keys("aBOOM\n").screen();
    assert!(s.contains("BOOM could not be read"), "{s}");
}

#[test]
fn the_range_shows_every_method_with_its_ends() {
    for (w, h) in [(100, 30), (140, 40)] {
        let mut r = Rig::new(w, h, Some("KO"));
        let s = r.keys("8").screen();
        for want in ["Discounted cash flow", "Buyout, highest price", "peers", "Past year", "today $93.59"] {
            assert!(s.contains(want), "no {want:?} in\n{s}");
        }
        let s = r.key(KeyCode::Enter).screen();
        assert!(s.contains("Where this comes from") || s.contains("WHERE THIS COMES FROM"), "{s}");
    }
}

#[test]
fn news_about_an_earlier_company_is_dropped() {
    let mut r = Rig::new(140, 40, Some("KO"));
    // Peers are asked for, and another company opened before any of them arrive.
    r.app.on_key(KeyEvent::new(KeyCode::Char('5'), KeyModifiers::NONE));
    r.app.open("HD");
    while r.app.waiting() {
        r.app.poll();
    }
    assert!(r.app.figure("PeerCap.NUE").is_none());
    r.keys("5");
    assert!(r.app.figure("PeerCap.NUE").is_none(), "HD has no suggestions here");
}

/// Answers about other companies only once it is let go.
struct Late(std::sync::Mutex<std::sync::mpsc::Receiver<()>>, std::sync::atomic::AtomicUsize);
impl Source for Late {
    fn open(&self, t: &str) -> Result<Opened, Failure> {
        Fixtures.open(t)
    }
    fn known(&self) -> Vec<(String, String)> {
        vec![]
    }
    fn set_contact(&self, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn suggest(&self, _: &tieout_data::Company, _: f64) -> Vec<String> {
        ["NUE", "DAL", "UNP"].map(String::from).to_vec()
    }
    fn party(&self, t: &str) -> Result<Party, Failure> {
        let p = Fixtures.party(t);
        let _ = self.0.lock().unwrap().recv();
        self.1.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        p
    }
}
fn press(app: &mut App, s: &str) {
    for c in s.chars() {
        app.on_key(KeyEvent::new(if c == '\n' { KeyCode::Enter } else { KeyCode::Char(c) }, KeyModifiers::NONE));
    }
}
fn late() -> (App, std::sync::mpsc::Sender<()>, Arc<Late>) {
    let (go, wait) = std::sync::mpsc::channel();
    let source = Arc::new(Late(std::sync::Mutex::new(wait), Default::default()));
    let mut app = App::new(source.clone(), Settings { motion: false, ..Settings::plain() });
    app.open("KO");
    app.finish_loading();
    (app, go, source)
}

#[test]
fn a_peer_that_arrives_after_another_company_is_opened_is_ignored() {
    let (mut app, go, source) = late();
    press(&mut app, "5"); // Three readers are now busy with KO's peers.
    app.open("HD");
    while app.waiting() {
        app.poll();
    }
    drop(go);
    while source.1.load(std::sync::atomic::Ordering::SeqCst) < 3 {
        std::thread::yield_now();
    }
    for _ in 0..50 {
        std::thread::sleep(std::time::Duration::from_millis(2));
        app.poll();
    }
    assert!(app.figure("PeerCap.NUE").is_none() && app.figure("PeerCap.DAL").is_none());
}

#[test]
fn an_arriving_peer_leaves_the_cursor_where_it_is() {
    let (mut app, go, _) = late();
    press(&mut app, "56");
    // Cash interest has no figure in the first column.
    assert!(app.select("BuyoutInterest.FY27E"));
    app.on_key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE));
    drop(go);
    app.finish_loading();
    assert!(app.figure("PeerCap.NUE").is_some());
    app.on_key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
    assert_eq!(app.figure("OfferPremium"), Some(0.30), "a key meant for the table changed the premium");
}

#[test]
fn a_company_chosen_to_buy_while_it_loads_as_a_peer_is_bought() {
    let (mut app, go, _) = late();
    press(&mut app, "7aUNP\n");
    drop(go);
    app.finish_loading();
    assert!(app.figure("OtherPrice.UNP").is_some());
    let label = |k: &str| app.figure(k).is_some();
    assert!(label("DealPrice") && app.target() == Some("UNP"), "{:?}", app.target());
}

#[test]
fn a_figure_missing_for_the_target_is_named_and_can_be_typed() {
    let mut r = Rig::new(140, 40, Some("KO"));
    let s = r.keys("7aGAP\n").screen();
    assert!(s.contains("Shares outstanding") && !s.contains("makes a loss"), "{s}");
    assert!(r.app.select("OtherShares.GAP") && r.app.sheet() == SheetId::Merger);
    r.keys("e600000000\n");
    r.app.select("OtherClaims.GAP");
    r.keys("e1000000000\n");
    assert!(r.app.figure("Accretion.FY27E").unwrap().is_finite(), "{}", r.screen());
    assert_eq!(r.app.figure("DealPremium"), Some(0.30));
}

/// No word may be cut off on the screens that go deeper, apart from the notes beside figures.
#[test]
fn the_deeper_screens_fit_both_windows() {
    std::thread::scope(|s| {
        for t in ["KO", "DAL", "JPM"] {
            for (w, h) in [(100, 30), (140, 40), (240, 70)] {
                s.spawn(move || {
                    let mut r = Rig::new(w, h, Some(t));
                    for key in ["9", "0", "O", "H", "S"] {
                        let s = r.keys(key).screen();
                        let head = s.lines().take(9).collect::<Vec<_>>().join("\n");
                        assert!(!head.contains('…'), "{t} {key} {w}×{h}\n{s}");
                        assert!(s.lines().last().unwrap().contains("? help"), "{s}");
                    }
                });
            }
        }
    });
}

#[test]
fn credit_shows_a_rating_and_what_lenders_would_get_back() {
    let mut r = Rig::new(140, 40, Some("KO"));
    let s = r.keys("9").screen();
    for want in ["rating implied by interest cover", "could carry", "Altman score", "would repay", "in a downturn"] {
        assert!(s.contains(want), "no {want:?} in\n{s}");
    }
    // Every year of the table can be reached, though not all fit at once.
    assert!(!s.contains("FY30E   FY"), "{s}");
    r.app.select("StressEbitda.FY30E");
    let s = r.screen();
    assert!(s.lines().any(|l| l.contains("FY29E") && l.contains("FY30E") && l.contains('‹')), "{s}");
}

#[test]
fn risk_follows_the_assumptions_and_repeats_itself() {
    let mut r = Rig::new(140, 40, Some("KO"));
    let first = r.keys("0").screen();
    for want in ["median of 20,000 futures", "Worth more than today's", "worth less", "Growth, yearly spread", "What moves it"] {
        assert!(first.to_lowercase().contains(&want.to_lowercase()), "no {want:?} in\n{first}");
    }
    assert!(r.app.select("RiskGrowth"));
    let wider = r.key(KeyCode::Right).screen();
    assert_ne!(first, wider);
    assert_eq!(r.keys("u").screen().lines().take(30).collect::<Vec<_>>(), first.lines().take(30).collect::<Vec<_>>());
}

#[test]
fn a_company_that_owes_less_than_it_is_worth_even_then_is_not_said_to_fail() {
    let mut r = Rig::new(140, 40, Some("MSFT"));
    let s = r.keys("9").screen();
    assert!(s.contains("Recovery test does not apply") && !s.contains("A failure would repay"), "{s}");
    let s = Rig::new(100, 30, Some("MSFT")).keys("9").screen();
    assert!(!s.lines().take(9).any(|l| l.contains('…')), "{s}");
}

#[test]
fn futures_worth_nothing_are_counted_but_do_not_flatten_the_chart() {
    let mut r = Rig::new(140, 40, Some("DAL"));
    let s = r.keys("0").screen();
    assert!(s.contains("Worthless in") && s.contains("worth nothing are not drawn"), "{s}");
    // More than a third of the chart's lines are filled past its first bar.
    let tall = s.lines().skip(10).take(18).filter(|l| l.chars().skip(6).take(40).any(|c| c == '█')).count();
    assert!(tall > 6, "{tall} lines\n{s}");
}

#[test]
fn the_label_of_todays_price_never_runs_into_its_neighbours() {
    for t in ["DAL", "KO", "NUE", "HD", "JPM", "WMT", "XOM"] {
        for w in [100, 120, 140, 180] {
            let mut r = Rig::new(w, 40, Some(t));
            let s = r.keys("0").screen();
            let line = s.lines().find(|l| l.contains("$93.59") && !l.contains("Worth more than") && !l.contains('%')).unwrap_or_else(|| panic!("{t} {w}\n{s}"));
            let rest = line.replacen("today $93.59", "", 1).replacen("worth less ", "", 1).replacen("worth more", "", 1);
            assert!(rest.trim().is_empty(), "{t} at {w}: {line}");
        }
    }
}

#[test]
fn options_price_flexibility_and_say_what_is_missing() {
    let mut r = Rig::new(140, 40, Some("KO"));
    let s = r.keys("O").screen();
    for want in ["a share for being able to expand or close", "Either of the two", "When to act", "On top of the plan's"] {
        assert!(s.to_lowercase().contains(&want.to_lowercase()), "no {want:?} in\n{s}");
    }
    // A sale worth more than the business: closing it at once is best, and the screen says so.
    for (key, share) in [("SellReceivables", "100"), ("SellInventory", "100"), ("SellFixed", "100")] {
        assert!(r.app.select(key));
        r.keys("e").keys(share).key(KeyCode::Enter);
    }
    r.keys("4");
    assert!(r.app.select("MarginShift"));
    r.keys("e").keys("-24").key(KeyCode::Enter);
    r.keys("O");
    let s = r.screen();
    assert!(s.contains("Closing today is worth more"), "{s}");
}

#[test]
fn the_hindcast_compares_old_forecasts_with_what_happened() {
    let mut r = Rig::new(140, 40, Some("KO"));
    let s = r.keys("H").screen();
    for want in ["typical miss on revenue, one year ahead", "guess of no change", "From the FY20 report", "as reported", "not a trading signal", "should hold 90%"] {
        assert!(s.to_lowercase().contains(&want.to_lowercase()), "no {want:?} in\n{s}");
    }
    let s = r.key(KeyCode::Left).screen();
    assert!(s.to_lowercase().contains("from the fy19 report"), "{s}");
    let s = r.key(KeyCode::Down).key(KeyCode::End).screen();
    assert!(s.contains("No later annual report"), "{s}");
}

/// The table of misses keeps to its own side of the line, down to the count at its end.
#[test]
fn the_hindcast_table_does_not_run_into_the_chart() {
    let mut r = Rig::new(140, 40, Some("KO"));
    let screen: String = r.keys("H").screen();
    let head: Vec<&str> = screen.lines().filter(|l| l.contains("No change") && l.contains("In band")).collect();
    assert_eq!(head.len(), 2, "{screen}");
    for l in head {
        let before = l.split('│').next().unwrap();
        assert!(before.trim_end().ends_with("Width Tests"), "{screen}");
    }
    let row = screen.lines().find(|l| l.contains("1 year ")).unwrap();
    assert!(row.split('│').next().unwrap().trim_end().ends_with(" 16"), "{screen}");
}

#[test]
fn a_company_too_young_for_a_hindcast_says_so() {
    // Coca-Cola as of mid-2011, when two of its annual reports carried tagged figures.
    let mut r = Rig::new(140, 40, Some("YOUNG"));
    let s = r.keys("H").screen();
    assert!(s.contains("say little") && !s.contains("typical miss"), "{s}");
}

#[test]
fn brackets_step_through_every_screen_and_back() {
    use tieout_models::SheetId::*;
    let mut r = Rig::new(140, 40, Some("KO"));
    let mut seen = vec![r.app.sheet()];
    for _ in 0..13 {
        r.keys("]");
        seen.push(r.app.sheet());
    }
    assert_eq!(seen, [Value, Peers, Buyout, Merger, Range, Credit, Risk, Options, Hindcast, Filings, Forecast, Stub, Capital, Value]);
    r.keys("[");
    assert_eq!(r.app.sheet(), Capital);
    let mut b = Rig::new(140, 40, Some("JPM"));
    b.keys("9O5");
    assert_eq!(b.app.sheet(), Value);
    b.keys("]");
    assert_eq!(b.app.sheet(), Risk);
}

#[test]
fn a_banks_screens_speak_of_equity() {
    let mut r = Rig::new(140, 40, Some("JPM"));
    let s = r.keys("3").screen();
    assert!(s.contains("cost of equity, the discount rate") && s.contains("for a beta of") && !s.contains("EBITDA"), "{s}");
    let s = r.keys("4").screen();
    assert!(s.contains("book value instead") && !s.contains("EBITDA"), "{s}");
    let s = r.keys("v").screen();
    assert!(s.contains("Return on common equity") && !s.contains("Operating margin"), "{s}");
}

/// What no one could mean is refused where it is typed, with the limits, and the figure stays.
#[test]
fn a_figure_outside_its_limits_is_refused() {
    let mut r = Rig::new(140, 44, Some("KO"));
    r.keys("4");
    assert!(r.app.select("TerminalTax"));
    let before = r.screen();
    r.keys("e").keys("120").key(KeyCode::Enter);
    let s = r.screen();
    assert!(s.contains("This goes from 0.0% to 100.0%"), "{s}");
    r.key(KeyCode::Esc);
    assert_eq!(r.screen().lines().skip(3).collect::<Vec<_>>(), before.lines().skip(3).collect::<Vec<_>>());
}

#[test]
fn a_question_about_the_plan_is_asked_beside_its_value() {
    let mut r = Rig::new(140, 50, Some("KO"));
    r.keys("4");
    assert!(!r.screen().contains("Worth a look"));
    assert!(r.app.select("GrowthShift"));
    r.keys("e").keys("-60").key(KeyCode::Enter);
    let s = r.screen().to_lowercase();
    assert!(s.contains("worth a look") && s.contains("covenant"), "{s}");
}

#[test]
fn a_workbook_opens_with_its_own_cases_and_peers() {
    let mut r = Rig::new(140, 40, Some("ko.xlsx"));
    let s = r.screen();
    assert!(s.contains("1 change read from ko.xlsx") && s.contains("Upside"), "{s}");
    assert_eq!(r.app.figure("TerminalGrowth"), Some(0.031));
    // Its peers are not replaced by those the app would propose.
    r.keys("5");
    let s = r.screen();
    assert!(s.contains("NUE") && !s.contains("UNP"), "{s}");
    assert_eq!(r.app.figure("TerminalGrowth"), Some(0.031));
    // Back to what Tieout would use, and undone.
    assert!(r.app.select("TerminalGrowth"));
    r.keys("r");
    assert_ne!(r.app.figure("TerminalGrowth"), Some(0.031));
    r.keys("u");
    assert_eq!(r.app.figure("TerminalGrowth"), Some(0.031));
}
