//! Drives the whole app with key presses against an in-memory terminal.
#[path = "../../models/tests/common/mod.rs"]
mod common;

use std::sync::Arc;

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use tieout_data::Statements;
use tieout_models::{Book, CompanyModel, Options, SheetId};
use tieout_tui::{App, Failure, Opened, Settings, Source, Subject};

struct Fixtures;
impl Source for Fixtures {
    fn open(&self, query: &str) -> Result<Opened, Failure> {
        match query {
            "NOPE" => return Err(Failure::Other("SEC has no company with that ticker".into())),
            "ZZZ" => return Err(Failure::NeedsContact),
            _ => {}
        }
        let c = common::company(query);
        let s = Statements::from_company(&c, 10).unwrap();
        let subject = match CompanyModel::build(&c, &s, &common::market(93.59), &Options::default()) {
            Ok(m) => Subject::Valued(m),
            Err(e) => Subject::Filings(Book::filings(&c, &s).unwrap(), e.to_string()),
        };
        Ok(Opened { subject, company: c, statements: s, origin: "test data".into() })
    }
    fn known(&self) -> Vec<(String, String)> {
        [("KO", "Coca-Cola"), ("HD", "Home Depot"), ("JPM", "JPMorgan Chase")].map(|(a, b)| (a.into(), b.into())).to_vec()
    }
    fn set_contact(&self, _: &str) -> Result<(), String> {
        Ok(())
    }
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
fn every_screen_draws_at_both_sizes_and_moves_without_trouble() {
    for (w, h) in [(100, 30), (140, 40), (220, 70)] {
        for t in ["KO", "JPM", "F"] {
            let mut r = Rig::new(w, h, Some(t));
            for k in "1234".chars() {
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
fn bank_shows_filings_and_says_why_there_is_no_value() {
    let mut r = Rig::new(140, 40, Some("JPM"));
    let s = r.screen();
    assert_eq!(r.app.sheet(), SheetId::Filings);
    assert!(s.contains("Total assets") && s.to_lowercase().contains("bank"), "{s}");
    assert!(!s.contains("4 Value"), "{s}");
}

#[test]
fn cases_inherit_from_base_and_compare_side_by_side() {
    let mut r = Rig::new(140, 40, Some("KO"));
    let base = r.value();
    r.keys("c");
    let up = r.value();
    assert!(up > base);
    r.keys("c");
    assert!(r.value() < base);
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
    assert!(s.contains("Base") && s.contains("Upside") && s.contains("Downside") && s.contains("Mine"), "{s}");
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
    r.key(KeyCode::Esc).keys("v");
    let (a, b) = panel(&r.screen());
    assert!(b - a < 18, "{}", r.screen());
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
