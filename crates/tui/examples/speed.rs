//! Measures what a person waits for, and writes it down.
//! `cargo build --release && cargo run --release -p tieout-tui --example speed -- docs/benchmarks.md`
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
        Ok(Opened { subject: Subject::Valued(model), company, statements, market: common::market(93.59), origin: String::new(), plan: None })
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

/// What was measured, and the median and the slowest hundredth in seconds.
struct Row(String, f64, f64, usize);

#[derive(Default)]
struct Report(Vec<Row>);

impl Report {
    fn add(&mut self, what: &str, mut t: Vec<f64>) {
        t.sort_by(f64::total_cmp);
        let at = |q: f64| t[((t.len() - 1) as f64 * q).round() as usize];
        println!("{what:62} {:>8} {:>8}   n = {}", time(at(0.5)), time(at(0.99)), t.len());
        self.0.push(Row(what.into(), at(0.5), at(0.99), t.len()));
    }
    fn median(&self, what: &str) -> f64 {
        self.0.iter().find(|r| r.0 == what).unwrap_or_else(|| panic!("{what} was not measured")).1
    }
}

fn time(s: f64) -> String {
    match s {
        s if s < 1e-3 => format!("{:.0} µs", s * 1e6),
        s if s < 1e-2 => format!("{:.1} ms", s * 1e3),
        s if s < 1.0 => format!("{:.0} ms", s * 1e3),
        s => format!("{s:.1} s"),
    }
}

fn clock(n: usize, mut f: impl FnMut(usize)) -> Vec<f64> {
    (0..n)
        .map(|i| {
            let t = Instant::now();
            f(i);
            t.elapsed().as_secs_f64()
        })
        .collect()
}

fn say(program: &str, args: &[&str]) -> String {
    let out = std::process::Command::new(program).args(args).output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
    out.ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "unknown".into())
}

const GROWTH: &str = "Edit growth in every year, value recomputed";
const FRAME: &str = "Value screen, 140 × 40: key press to finished frame";
const START: &str = "Start the program, load Coca-Cola from the data shipped with it, print its valuation, exit";
const FUTURES: &str = "100,000 futures of the forecast and its value";

fn main() {
    let mut r = Report::default();
    let m = match Fixtures.open("KO") {
        Ok(Opened { subject: Subject::Valued(m), .. }) => m,
        _ => unreachable!(),
    };
    let alone = m.model.ids().count();
    let mut s = m.start.clone();
    let rate = m.model.find("TerminalGrowth").unwrap();
    let growth = m.keys.growth_shift;
    for (what, cell) in [("Edit terminal growth, value recomputed", rate), (GROWTH, growth)] {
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
        r.add(what, t);
    }
    let touched = m.model.set(&mut m.start.clone(), &[(growth, 0.01)]).len();
    r.add("Recompute every cell from nothing", clock(2_000, |_| assert!(m.model.get(&m.model.state(), m.keys.value) > 0.0)));
    r.add(FUTURES, clock(40, |i| assert_eq!(m.simulate(&m.start, 100_000, i as u64).trials, 100_000)));
    let sweep = m.model.sweep(&[growth, m.keys.wacc_shift], &[m.keys.value]);
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    let shift = |i: usize, x: &mut [f64]| {
        x[0] = (i % 401) as f64 * 1e-4 - 0.02;
        x[1] = (i % 199) as f64 * 1e-4 - 0.01;
    };
    let mut scale = vec![];
    for threads in [1, 2, 4, 8, 12].into_iter().filter(|&n| n <= cores) {
        let mut t = clock(15, |_| assert_eq!(sweep.run_on(threads, &m.start, 100_000, shift).len(), 100_000));
        t.sort_by(f64::total_cmp);
        println!("100,000 runs on {threads} threads {}", time(t[7]));
        scale.push((threads, t[7]));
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
        r.add(&format!("Value screen, {w} × {h}: key press to finished frame"), t);
    }

    // The buyout, with six peers and a target in the same model.
    let mut app = App::new(Arc::new(Fixtures), Settings { motion: true, ..Settings::plain() });
    app.open("KO");
    app.finish_loading();
    let mut term = Terminal::new(TestBackend::new(140, 40)).unwrap();
    for (key, what) in [('6', "Buyout screen with six peers: the same"), ('8', "Range screen: change of case to finished frame")] {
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
        r.add(what, t);
    }
    for (key, cell, what) in [('9', "DownsideRevenue", "Credit screen: key press to finished frame"), ('0', "RiskGrowth", "Simulation screen, 20,000 futures: the same"), ('O', "OptionYears", "Options screen: the same")] {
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
        r.add(what, t);
    }
    let past = common::company("KO");
    let t = (0..25)
        .map(|_| {
            let t = Instant::now();
            assert!(Hindcast::new(&past).is_ok());
            t.elapsed().as_secs_f64()
        })
        .collect();
    r.add("Hindcast: a model for each of 17 annual reports", t);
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
    r.add("Whole model built, with six peers and a target", t);
    let whole = CompanyModel::build(&company, &statements, &common::market(93.59), &o).unwrap();
    r.add("Excel workbook written, 20,000 futures included", clock(25, |_| assert!(whole.to_xlsx(&whole.start).unwrap().len() > 50_000)));

    // The real program, as a person starts it, from the filings shipped inside it.
    let program = std::env::current_exe().unwrap().parent().unwrap().parent().unwrap().join("tieout");
    let home = std::env::temp_dir().join(format!("tieout-speed-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    let run = |_| {
        let out = std::process::Command::new(&program).args(["dcf", "KO", "--offline"]).env("TIEOUT_HOME", &home).output();
        assert!(out.expect("build the program first: cargo build --release").status.success());
    };
    run(0);
    r.add(START, clock(60, run));
    std::fs::remove_dir_all(&home).unwrap();

    if let Some(path) = std::env::args().nth(1) {
        std::fs::write(&path, page(&r, &scale, alone, cells, touched)).unwrap();
        println!("wrote {path}");
    }
}

fn page(r: &Report, scale: &[(usize, f64)], alone: usize, cells: usize, touched: usize) -> String {
    use std::fmt::Write;
    let mut p = String::new();
    let machine = format!("{}, {} cores, macOS {}", say("sysctl", &["-n", "machdep.cpu.brand_string"]), say("sysctl", &["-n", "hw.physicalcpu"]), say("sw_vers", &["-productVersion"]));
    let _ = write!(
        p,
        "# Benchmarks\n\nWritten by the program that measures them, on {}. Machine: {machine}. {}.\n\n```bash\ncargo build --release\ncargo run --release -p tieout-tui --example speed -- docs/benchmarks.md\n```\n\n## Against the targets\n\nThe targets were set in the design, before anything was built.\n\n| | Target | Measured, median |\n|---|---|---|\n",
        say("date", &["+%-d %B %Y"]),
        say(&std::env::var("RUSTC").unwrap_or_else(|_| "rustc".into()), &["--version"]).split(" (").next().unwrap(),
    );
    for (what, target, limit, key) in [("Edit an assumption, new value", "under 1 ms", 1e-3, GROWTH), ("Key press to finished frame", "under 16 ms", 16e-3, FRAME), ("Start from saved data", "under 200 ms", 0.2, START), ("100,000 futures of the forecast and its value", "under 1 s", 1.0, FUTURES)] {
        let got = r.median(key);
        let _ = writeln!(p, "| {what} | {target} | {}{} |", time(got), if got < limit { "" } else { " (**missed**)" });
    }
    let _ = write!(p, "\n## Everything measured\n\n| | Median | 99th percentile | Runs |\n|---|---|---|---|\n");
    for Row(what, a, b, n) in &r.0 {
        let _ = writeln!(p, "| {what} | {} | {} | {n} |", time(*a), time(*b));
    }
    let _ = write!(p, "\n## Threads\n\n100,000 runs of the model with growth and the discount rate varied, no random draws. The machine's cores are not all equally fast.\n\n| Threads | Time | Against one |\n|---|---|---|\n");
    for (n, t) in scale {
        let _ = writeln!(p, "| {n} | {} | {:.1}× |", time(*t), scale[0].1 / t);
    }
    let _ = write!(
        p,
        "\n## Method\n\n- Coca-Cola's model: {alone} cells, or {cells} with six peers and a company to buy. Real filings, the ones shipped with the app or its tests.\n- An edit recomputes only what depends on it: {touched} cells for a change to growth in every year. Loops, such as interest on average debt, are solved again each time.\n- A frame is the whole path from key press to a finished screen in memory. The time the terminal takes to paint it is not included.\n- The value screen's frame includes the sensitivity chart, the 25-cell grid and the reverse DCF, recomputed on each key press.\n- Start-up is a new process each time, after one unmeasured run, so the operating system has the program in memory.\n- With fewer than 100 runs, the 99th percentile is close to the slowest run.\n"
    );
    p
}
