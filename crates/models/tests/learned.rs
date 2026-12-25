//! The forecaster that learned from past reports.
mod common;
#[path = "../examples/panel/mod.rs"]
#[allow(dead_code)]
mod panel;

use std::io::Read;

use tieout_data::Statements;
use tieout_models::learned::{self, Fit, Loss, Report, SIGNALS};
use tieout_models::{CompanyModel, Defaults, Hindcast, Options};

const N: usize = SIGNALS.len();

fn shipped() -> Vec<panel::Row> {
    let mut text = String::new();
    let file = std::fs::File::open(concat!(env!("CARGO_MANIFEST_DIR"), "/data/panel.tsv.gz")).unwrap();
    flate2::read::GzDecoder::new(file).read_to_string(&mut text).unwrap();
    panel::read(&text)
}

/// Examples that follow a line exactly: two up for the first signal, one down for the third, from a half.
fn on_a_line(n: usize) -> (Vec<[f64; N]>, Vec<f64>) {
    let mut state = 7u64;
    let mut draw = || {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (state >> 33) as f64 / (1u64 << 31) as f64 - 0.5
    };
    let x: Vec<[f64; N]> = (0..n).map(|_| std::array::from_fn(|_| draw())).collect();
    let y = x.iter().map(|r| 0.5 + 2.0 * r[0] - r[2]).collect();
    (x, y)
}

#[test]
fn a_fit_finds_the_line_its_examples_follow() {
    let (x, y) = on_a_line(400);
    for loss in [Loss::Squared, Loss::Plain] {
        let f = Fit::new(&x, &y, 0.0, loss).unwrap();
        for (r, t) in x.iter().zip(&y) {
            assert!((f.at(r) - t).abs() < 1e-5, "{loss:?}");
        }
        let parts = f.parts(&x[0]);
        assert!((f.base + parts.iter().sum::<f64>() - f.at(&x[0])).abs() < 1e-12, "the parts add up to the forecast");
        assert!(parts.iter().enumerate().all(|(j, p)| j == 0 || j == 2 || p.abs() < 1e-5), "nothing is put down to signals that do nothing");
    }
    assert!(Fit::new(&x[..50], &y[..50], 0.0, Loss::Squared).is_none(), "too few examples to learn from");
}

#[test]
fn plain_misses_are_swayed_less_by_a_few_wild_years() {
    let (x, mut y) = on_a_line(400);
    for t in y.iter_mut().step_by(20) {
        *t += 50.0;
    }
    let far = |loss| (Fit::new(&x, &y, 0.0, loss).unwrap().at(&[0.0; N]) - 0.5).abs();
    assert!(far(Loss::Plain) < 0.02 && far(Loss::Squared) > 1.0, "{} {}", far(Loss::Plain), far(Loss::Squared));
}

#[test]
fn a_strong_pull_leaves_only_what_is_typical() {
    let (x, y) = on_a_line(401);
    let f = Fit::new(&x, &y, 1e9, Loss::Plain).unwrap();
    let mut sorted = y.clone();
    sorted.sort_by(f64::total_cmp);
    assert!((f.at(&x[0]) - sorted[200]).abs() < 0.01 && (f.at(&x[1]) - f.at(&x[2])).abs() < 1e-6);
}

#[test]
fn learning_uses_nothing_filed_after_its_day() {
    let rows = shipped();
    let day = panel::day(2017);
    let mut changed = rows.clone();
    for r in changed.iter_mut().filter(|r| r.filed > day) {
        r.report.revenue = r.report.revenue.map(|x| 3.0 * x);
        r.report.profit = r.report.profit.map(|x| -x);
    }
    changed.retain(|r| r.filed <= panel::day(2020));
    let learn = |rows: &[panel::Row], day| panel::learn(&panel::cases(rows), day, 0.1, Loss::Plain);
    assert_eq!(learn(&rows, day), learn(&changed, day));
    assert_ne!(learn(&rows, panel::day(2019)), learn(&changed, panel::day(2019)), "the change is one that would show");
}

#[test]
fn the_reports_it_learned_from_are_the_filed_ones() {
    let rows = shipped();
    // As text, because a year no filing gives is NaN, which equals nothing.
    assert_eq!(panel::write(&panel::read(&panel::write(&rows))), panel::write(&rows));
    for t in ["KO", "DAL", "NUE"] {
        let c = common::company(t);
        let kept: Vec<_> = rows.iter().filter(|r| r.cik == c.cik).collect();
        let again = panel::rows(&c, "2010-12-31".parse().unwrap());
        assert!(kept.len() >= 14, "{t}: {}", kept.len());
        for r in kept {
            let a = again.iter().find(|a| a.report.end == r.report.end).unwrap();
            assert_eq!(format!("{:?} {}", a.report, a.filed), format!("{:?} {}", r.report, r.filed), "{t}");
            // The defaults of that day, kept to six places.
            for (a, b) in a.default.iter().zip(&r.default) {
                assert!((a.growth - b.growth).abs() < 1e-6 && (a.margin - b.margin).abs() < 1e-6, "{t} {}", r.report.end);
            }
        }
    }
}

#[test]
fn the_shipped_weights_are_dated_and_read_back_as_written() {
    let day = |d: &str| d.parse::<chrono::NaiveDate>().unwrap();
    assert!(learned::known(day("2012-06-30")).is_none(), "too little had been filed to learn from");
    let now = learned::known(day("2026-02-20")).unwrap();
    assert_eq!((now.until, now.fits.len()), (day("2025-12-31"), 5));
    assert_eq!(learned::known(day("2025-12-31")).unwrap().until, day("2024-12-31"));
    assert_eq!(learned::read(&learned::write(std::slice::from_ref(now))).unwrap(), [now.clone()]);
    assert!(learned::read("2025-12-31\t1\tgrowth\t0.1\n").is_none());
    // They are what training on the shipped reports gives.
    let again = panel::learn(&panel::cases(&shipped()), now.until, 0.01, Loss::Plain);
    let r = Report::read(&Statements::from_company(&common::company("HD"), 10).unwrap()).unwrap();
    for (a, b) in again.forecast(&r).unwrap().iter().zip(now.forecast(&r).unwrap()) {
        assert!((a.growth - b.growth).abs() < 1e-4 && (a.margin - b.margin).abs() < 1e-4, "{a:?} {b:?}");
    }
}

#[test]
fn a_model_follows_the_learned_forecast_of_its_filing_day() {
    let whole = common::company("HD");
    let filed = whole.facts.tag("Assets").iter().filter(|f| &*f.form == "10-K").map(|f| f.filed).max().unwrap();
    let c = whole.as_of(filed);
    let s = Statements::from_company(&c, 10).unwrap();
    let said = learned::known(filed).unwrap().forecast(&Report::read(&s).unwrap()).unwrap();
    let build = |defaults| CompanyModel::build(&c, &s, &common::market(400.0), &Options { defaults, ..Default::default() }).unwrap();
    let (m, usual) = (build(Defaults::Learned), build(Defaults::Averages));
    let get = |m: &CompanyModel, k: String| m.model.get(&m.start, m.model.find(&k).unwrap());
    let last = get(&m, format!("Revenue.{}", m.last_actual));
    for (p, a) in m.forecast_labels.iter().zip(&said) {
        let sales = get(&m, format!("Revenue.{p}"));
        assert!((sales / last / a.growth.exp() - 1.0).abs() < 1e-9, "{p}");
        // The model also charges depreciation beyond its past share of sales, which the learned margin does not know of.
        let margin = (get(&m, format!("OperatingIncome.{p}")) + get(&m, format!("ExtraDepreciation.{p}"))) / sales;
        assert!((margin - a.margin).abs() < 1e-9, "{p}: {margin} {}", a.margin);
    }
    assert_ne!(get(&m, "GrowthRate.".to_string() + &m.forecast_labels[1]), get(&usual, "GrowthRate.".to_string() + &m.forecast_labels[1]));
}

#[test]
fn months_left_of_a_part_reported_year_keep_the_usual_defaults() {
    let build = |defaults| common::build_with("KO", 93.59, &Options { defaults, ..Default::default() });
    let (a, b) = (build(Defaults::Averages), build(Defaults::Learned));
    let first = &a.forecast_labels[0];
    let of = |m: &CompanyModel, k: &str| m.model.get(&m.start, m.model.find(&format!("{k}.{first}")).unwrap());
    for k in ["Revenue", "OperatingIncome"] {
        assert_eq!(of(&a, k), of(&b, k), "{k}");
    }
}

#[test]
fn a_hindcast_of_the_learned_forecast_starts_from_the_same_reports() {
    let c = common::company("KO");
    let [a, b] = [Defaults::Averages, Defaults::Learned].map(|d| Hindcast::with(&c, d).unwrap());
    let mut differ = 0;
    for (x, y) in a.vintages.iter().zip(&b.vintages) {
        assert_eq!((x.filed, x.revenue, x.margin), (y.filed, y.revenue, y.margin));
        let same = x.points.iter().zip(&y.points).all(|(p, q)| p.revenue.forecast == q.revenue.forecast);
        // Before anything was learned, the usual defaults stand.
        assert!(same || learned::known(x.filed).is_some(), "{}", x.filed);
        differ += usize::from(!same);
    }
    assert!(differ >= 8);
}
