//! Measures what a person waits for. `cargo run --release -p tieout-tui --example speed`
#[path = "../../models/tests/common/mod.rs"]
#[allow(dead_code)]
mod common;

use std::sync::Arc;
use std::time::Instant;

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use tieout_data::Statements;
use tieout_models::{CompanyModel, Hindcast, Options, Party};
use tieout_tui::{App, Failure, Opened, Settings, Source, Subject};

struct Fixtures;
impl Source for Fixtures {
    fn open(&self, t: &str) -> Result<Opened, Failure> {
        let company = common::company(t);
        let statements = Statements::from_company(&company, 10).unwrap();
        let model = CompanyModel::build(&company, &statements, &common::market(93.59), &Options::default()).unwrap();
        Ok(Opened { subject: Subject::Valued(model), company, statements, market: common::market(93.59), origin: String::new() })
    }
    fn suggest(&self, _: &tieout_data::Company, _: f64) -> Vec<String> {
        ["NUE", "DAL", "UNP", "HD", "NFLX", "CAT"].map(String::from).to_vec()
    }
    fn party(&self, t: &str) -> Result<Party, Failure> {
        Ok(Party::from_model(&common::build(t, 60.0)))
    }
    fn known(&self) -> Vec<(String, String)> {
        vec![]
    }
    fn set_contact(&self, _: &str) -> Result<(), String> {
        Ok(())
    }
}

fn report(what: &str, mut t: Vec<f64>) {
    t.sort_by(f64::total_cmp);
    let at = |q: f64| t[((t.len() - 1) as f64 * q) as usize] * 1e6;
    println!("{what:46} median {:8.1} µs   99th percentile {:8.1} µs   n = {}", at(0.5), at(0.99), t.len());
}

fn main() {
    let m = match Fixtures.open("KO") {
        Ok(Opened { subject: Subject::Valued(m), .. }) => m,
        _ => unreachable!(),
    };
    println!("{} cells", m.model.ids().count());
    let mut s = m.start.clone();
    let rate = m.model.find("TerminalGrowth").unwrap();
    let growth = m.keys.growth_shift;
    for (what, cell) in [("edit terminal growth, value recomputed", rate), ("edit growth in every year, value recomputed", growth)] {
        let mut sum = 0.0;
        let t = (0..20_000)
            .map(|i| {
                let t = Instant::now();
                m.model.set(&mut s, &[(cell, 0.02 + (i % 7) as f64 * 1e-3)]);
                sum += m.model.get(&s, m.keys.value);
                t.elapsed().as_secs_f64()
            })
            .collect();
        assert!(f64::is_finite(sum));
        report(what, t);
    }
    for n in [2_000, 100_000] {
        let t = (0..20)
            .map(|i| {
                let t = Instant::now();
                assert_eq!(m.simulate(&m.start, n, i).trials, n);
                t.elapsed().as_secs_f64()
            })
            .collect();
        report(&format!("{n} trials of the whole model"), t);
    }
    for (w, h) in [(100, 30), (140, 40), (240, 70)] {
        let mut app = App::new(Arc::new(Fixtures), Settings { motion: true, ..Settings::plain() });
        app.open("KO");
        app.finish_loading();
        app.select("TerminalGrowth");
        let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
        term.draw(|f| app.draw(f)).unwrap();
        let t = (0..1_000)
            .map(|i| {
                let t = Instant::now();
                app.on_key(KeyEvent::new(if i % 2 == 0 { KeyCode::Right } else { KeyCode::Left }, KeyModifiers::NONE));
                term.draw(|f| app.draw(f)).unwrap();
                t.elapsed().as_secs_f64()
            })
            .collect();
        report(&format!("key press to finished frame, {w} × {h}"), t);
    }

    // The buyout, with six peers and a target in the same model.
    let mut app = App::new(Arc::new(Fixtures), Settings { motion: true, ..Settings::plain() });
    app.open("KO");
    app.finish_loading();
    let mut term = Terminal::new(TestBackend::new(140, 40)).unwrap();
    for (key, what) in [('6', "buyout: key press to finished frame"), ('8', "range of values: case change to finished frame")] {
        app.on_key(KeyEvent::new(KeyCode::Char('5'), KeyModifiers::NONE));
        app.finish_loading();
        app.on_key(KeyEvent::new(KeyCode::Char(key), KeyModifiers::NONE));
        term.draw(|f| app.draw(f)).unwrap();
        let t = (0..500)
            .map(|i| {
                let t = Instant::now();
                let k = if key == '8' { KeyCode::Char('c') } else if i % 2 == 0 { KeyCode::Right } else { KeyCode::Left };
                app.on_key(KeyEvent::new(k, KeyModifiers::NONE));
                term.draw(|f| app.draw(f)).unwrap();
                t.elapsed().as_secs_f64()
            })
            .collect();
        report(what, t);
    }
    for (key, cell, what) in [('9', "DownsideRevenue", "credit: key press to finished frame"), ('0', "RiskGrowth", "risk, 20,000 futures: key press to finished frame"), ('O', "OptionYears", "options: key press to finished frame")] {
        app.on_key(KeyEvent::new(KeyCode::Char(key), KeyModifiers::NONE));
        assert!(app.select(cell));
        let t = (0..200)
            .map(|i| {
                let t = Instant::now();
                app.on_key(KeyEvent::new(if i % 2 == 0 { KeyCode::Right } else { KeyCode::Left }, KeyModifiers::NONE));
                term.draw(|f| app.draw(f)).unwrap();
                t.elapsed().as_secs_f64()
            })
            .collect();
        report(what, t);
    }
    let past = common::company("KO");
    let t = (0..5)
        .map(|_| {
            let t = Instant::now();
            assert!(Hindcast::new(&past).is_ok());
            t.elapsed().as_secs_f64()
        })
        .collect();
    report("hindcast: a model for each of 17 annual reports", t);
    let parties: Vec<Party> = Fixtures.suggest(&common::company("KO"), 1.0).iter().map(|t| Party::from_model(&common::build(t, 60.0))).collect();
    let (company, o) = (common::company("KO"), Options { target: parties.first().cloned(), peers: parties, ..Default::default() });
    let statements = Statements::from_company(&company, 10).unwrap();
    let mut cells = 0;
    let t = (0..100)
        .map(|_| {
            let t = Instant::now();
            cells = CompanyModel::build(&company, &statements, &common::market(93.59), &o).unwrap().model.ids().count();
            t.elapsed().as_secs_f64()
        })
        .collect();
    report(&format!("whole model rebuilt with six peers, {cells} cells"), t);
}
