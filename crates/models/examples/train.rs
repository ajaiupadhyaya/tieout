//! Trains the forecaster of sales and margin, and scores it on years it has not seen.
//!
//! The rule was set before the kept years were scored: a learned forecast, of sales or of margin, becomes a default
//! only if on reports filed after 2018 it is closer on average than both the defaults and a guess of no change,
//! by more than chance explains, and closer for most companies.
//!
//! Run:  cargo run --release -p tieout-models --example train -- crates/models/data/panel.tsv.gz docs/forecaster.md
use std::collections::BTreeMap;
use std::fmt::Write;
use std::io::Read;
use std::time::Instant;

use chrono::{Datelike, NaiveDate};
use tieout_models::learned::{AHEAD, Ahead, Fit, Learned, Loss, SIGNALS};

#[path = "panel/mod.rs"]
#[allow(dead_code)]
mod panel;
use panel::Row;

/// Everything is chosen on results filed by the end of this year. Reports filed later are only scored.
const CHOSEN_BY: i32 = 2018;
/// Smaller companies than this, in sales at the time, are neither learned from nor scored.
const SMALLEST: f64 = 250e6;
const PULLS: [f64; 5] = [0.01, 0.1, 0.3, 1.0, 3.0];

/// A report, and what the years after it brought: when that was filed, and how it came out.
struct Case<'a> {
    row: &'a Row,
    signals: [f64; SIGNALS.len()],
    after: [Option<(NaiveDate, Ahead)>; AHEAD],
}

fn cases(rows: &[Row]) -> Vec<Case<'_>> {
    let mut by: BTreeMap<u64, Vec<&Row>> = BTreeMap::new();
    for r in rows {
        by.entry(r.cik).or_default().push(r);
    }
    let of = |row: &'_ Row| {
        let later = |n: usize| {
            let r = by[&row.cik].iter().find(|r| ((r.report.end - row.report.end).num_days() as f64 - 365.25 * n as f64).abs() < 20.0)?;
            Some((r.filed, Ahead { growth: (r.report.revenue[0] / row.report.revenue[0]).ln(), margin: r.report.margin(0) }))
        };
        std::array::from_fn(|i| later(i + 1))
    };
    rows.iter().filter(|r| r.report.revenue[0] >= SMALLEST).filter_map(|row| Some(Case { row, signals: row.report.signals()?, after: of(row) })).collect()
}

fn day(year: i32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, 12, 31).unwrap()
}

/// Fits on results filed by a day, for as many years ahead as there are enough of.
fn learn(all: &[Case], until: NaiveDate, pull: f64, loss: Loss) -> Learned {
    let mut fits = vec![];
    for i in 0..AHEAD {
        let seen = all.iter().filter_map(|c| c.after[i].filter(|a| a.0 <= until).map(|a| (c, a.1)));
        let (mut x, mut growth, mut margin) = (vec![], vec![], vec![]);
        for (c, a) in seen {
            x.push(c.signals);
            growth.push(a.growth.clamp(-1.0, 1.0));
            margin.push((a.margin - c.row.report.margin(0)).clamp(-0.3, 0.3));
        }
        match Fit::new(&x, &growth, pull, loss).zip(Fit::new(&x, &margin, pull, loss)) {
            Some(f) => fits.push(f),
            None => break,
        }
    }
    Learned { until, fits }
}

/// How far four forecasts of one year of one company were off: sales as the size of the log of forecast over actual, margin in points.
struct Miss {
    cik: u64,
    year: i32,
    ahead: usize,
    sales: [f64; WHO.len()],
    margin: [f64; WHO.len()],
}

const WHO: [&str; 4] = ["No change", "Tieout's defaults", "The typical company", "Learned"];
const LEARNED: usize = 3;

/// Scores reports filed in these years, each with what had been learned by the end of the year before.
fn score(all: &[Case], years: std::ops::RangeInclusive<i32>, results_by: NaiveDate, by_year: &BTreeMap<i32, [Learned; 2]>) -> Vec<Miss> {
    let mut out = vec![];
    for c in all.iter().filter(|c| years.contains(&c.row.filed.year())) {
        let Some([typical, learned]) = by_year.get(&(c.row.filed.year() - 1)) else { continue };
        let (t, l) = (typical.forecast(&c.row.report).unwrap(), learned.forecast(&c.row.report).unwrap());
        for (i, ((t, l), after)) in t.iter().zip(&l).zip(&c.after).enumerate() {
            let Some((filed, actual)) = after.filter(|a| a.0 <= results_by) else { continue };
            let said = [Ahead { growth: 0.0, margin: c.row.report.margin(0) }, c.row.default[i], *t, *l];
            out.push(Miss { cik: c.row.cik, year: filed.year(), ahead: i + 1, sales: said.map(|s| 100.0 * (s.growth - actual.growth).abs()), margin: said.map(|s| 100.0 * (s.margin - actual.margin).abs()) });
        }
    }
    out
}

type Pick = fn(&Miss) -> &[f64; WHO.len()];
const MEASURES: [(&str, Pick); 2] = [("Sales", |m| &m.sales), ("Margin", |m| &m.margin)];

/// The mean miss of each company, so that none counts for more.
fn own<'a>(misses: impl Iterator<Item = &'a Miss>, of: Pick) -> Vec<[f64; WHO.len()]> {
    let mut by: BTreeMap<u64, ([f64; WHO.len()], f64)> = BTreeMap::new();
    for m in misses {
        let e = by.entry(m.cik).or_default();
        e.0.iter_mut().zip(of(m)).for_each(|(a, b)| *a += b);
        e.1 += 1.0;
    }
    by.into_values().map(|(s, n)| s.map(|x| x / n)).collect()
}

fn mean(v: &[[f64; WHO.len()]]) -> [f64; WHO.len()] {
    std::array::from_fn(|k| v.iter().map(|x| x[k]).sum::<f64>() / v.len() as f64)
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    if v.is_empty() { f64::NAN } else { (v[(v.len() - 1) / 2] + v[v.len() / 2]) / 2.0 }
}

/// How much closer the learned forecast came than another, with the range that holds nine of ten
/// results when the companies are drawn again at random.
fn chance(each: &[[f64; WHO.len()]], other: usize) -> (f64, f64, f64) {
    let gain: Vec<f64> = each.iter().map(|x| x[other] - x[LEARNED]).collect();
    let mut state = 1u64;
    let mut draw = || {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        gain[(state >> 33) as usize % gain.len()]
    };
    let mut means: Vec<f64> = (0..10_000).map(|_| gain.iter().map(|_| draw()).sum::<f64>() / gain.len() as f64).collect();
    means.sort_by(f64::total_cmp);
    (gain.iter().sum::<f64>() / gain.len() as f64, means[500], means[9_499])
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut text = String::new();
    flate2::read::GzDecoder::new(std::fs::File::open(&args[0]).unwrap()).read_to_string(&mut text).unwrap();
    let rows = panel::read(&text);
    let all = cases(&rows);
    let newest = all.iter().map(|c| c.row.filed.year()).max().unwrap();
    let mut out = String::new();

    // Choosing how to learn, with results filed by the end of CHOSEN_BY and nothing else.
    let start = Instant::now();
    let typical = |y: i32| learn(&all, day(y), 1e9, Loss::Plain);
    let typicals: BTreeMap<i32, Learned> = (2012..CHOSEN_BY).map(|y| (y, typical(y))).collect();
    let mut tried = vec![];
    for loss in [Loss::Squared, Loss::Plain] {
        for pull in PULLS {
            let by: BTreeMap<i32, [Learned; 2]> = (2012..CHOSEN_BY).map(|y| (y, [typicals[&y].clone(), learn(&all, day(y), pull, loss)])).collect();
            let m = score(&all, 2013..=CHOSEN_BY, day(CHOSEN_BY), &by);
            let [s, p] = MEASURES.map(|(_, of)| mean(&own(m.iter(), of)));
            // Each measure against the defaults, so that sales and margin count the same.
            tried.push((s[LEARNED] / s[1] + p[LEARNED] / p[1], loss, pull, s, p, m.len()));
        }
    }
    tried.sort_by(|a, b| a.0.total_cmp(&b.0));
    writeln!(out, "## Choosing how to learn, on results filed by {CHOSEN_BY}\n\n| Misses made least | Pull to nothing | Sales miss | Margin miss | Forecasts |\n|---|---:|---:|---:|---:|").unwrap();
    for (_, loss, pull, s, p, n) in &tried {
        writeln!(out, "| {loss:?} | {pull} | {:.2} | {:.2} | {n} |", s[LEARNED], p[LEARNED]).unwrap();
    }
    let (_, loss, pull, s, p, _) = tried[0];
    writeln!(out, "\nFor comparison: {}\n", WHO.iter().take(3).enumerate().map(|(k, w)| format!("{w} {:.2} and {:.2}", s[k], p[k])).collect::<Vec<_>>().join("; ")).unwrap();
    writeln!(out, "Chosen: {loss:?}, {pull}. All of it took {:.1} s.\n", start.elapsed().as_secs_f64()).unwrap();

    // The years kept aside.
    let start = Instant::now();
    let by: BTreeMap<i32, [Learned; 2]> = (CHOSEN_BY..newest).map(|y| (y, [typical(y), learn(&all, day(y), pull, loss)])).collect();
    let took = start.elapsed();
    let kept = score(&all, CHOSEN_BY + 1..=newest, day(9999), &by);
    let frozen: BTreeMap<i32, [Learned; 2]> = by.keys().map(|&y| (y, by[&CHOSEN_BY].clone())).collect();
    let still = score(&all, CHOSEN_BY + 1..=newest, day(9999), &frozen);
    let companies = own(kept.iter(), MEASURES[0].1).len();
    writeln!(out, "## Reports filed after {CHOSEN_BY}: {} forecasts, {companies} companies\n", kept.len()).unwrap();
    for (name, of) in MEASURES {
        writeln!(out, "**{name}: mean miss, {}**\n\n| Forecast | 1 year | 2 years | 3 years | 4 years | 5 years | All | Median miss |\n|---|{}", if name == "Sales" { "% (log scale)" } else { "points of sales" }, "---:|".repeat(7)).unwrap();
        for (k, who) in WHO.iter().enumerate() {
            let cells: Vec<String> = (1..=AHEAD).map(|n| format!("{:.2}", mean(&own(kept.iter().filter(|m| m.ahead == n), of))[k])).collect();
            writeln!(out, "| {who} | {} | {:.2} | {:.2} |", cells.join(" | "), mean(&own(kept.iter(), of))[k], median(kept.iter().map(|m| of(m)[k]).collect())).unwrap();
        }
        writeln!(out, "| Learned by {CHOSEN_BY}, never again | {} | {:.2} | {:.2} |\n", (1..=AHEAD).map(|n| format!("{:.2}", mean(&own(still.iter().filter(|m| m.ahead == n), of))[LEARNED])).collect::<Vec<_>>().join(" | "), mean(&own(still.iter(), of))[LEARNED], median(still.iter().map(|m| of(m)[LEARNED]).collect())).unwrap();
        let each = own(kept.iter(), of);
        for (other, who) in WHO.iter().enumerate().take(LEARNED) {
            let (gain, lo, hi) = chance(&each, other);
            let closer = each.iter().filter(|x| x[LEARNED] < x[other]).count();
            writeln!(out, "- Closer than \"{who}\" by {gain:.2}, from {lo:.2} to {hi:.2}; closer for {closer} of {} companies.", each.len()).unwrap();
        }
        writeln!(out, "\n| Results filed in | {} | Forecasts |\n|---|{}---:|", WHO.join(" | "), "---:|".repeat(WHO.len())).unwrap();
        for y in CHOSEN_BY + 1..=newest {
            let v: Vec<&Miss> = kept.iter().filter(|m| m.year == y).collect();
            if !v.is_empty() {
                writeln!(out, "| {y} | {} | {} |", mean(&own(v.iter().copied(), of)).map(|x| format!("{x:.2}")).join(" | "), v.len()).unwrap();
            }
        }
        out.push('\n');
    }

    writeln!(out, "## What it learned by the end of {}\n\nEffect of one standard deviation more of each signal, one and five years ahead.\n\n| Signal | Mean | Deviation | Growth, 1 year | Growth, 5 years | Margin, 1 year | Margin, 5 years |\n|---|{}", newest - 1, "---:|".repeat(6)).unwrap();
    let last = &by[&(newest - 1)][1];
    let (a, b) = (&last.fits[0], last.fits.last().unwrap());
    for (j, s) in SIGNALS.iter().enumerate() {
        writeln!(out, "| {s} | {:.3} | {:.3} | {:+.2} | {:+.2} | {:+.2} | {:+.2} |", a.0.mean[j], a.0.spread[j], 100.0 * a.0.weight[j], 100.0 * b.0.weight[j], 100.0 * a.1.weight[j], 100.0 * b.1.weight[j]).unwrap();
    }
    writeln!(out, "| Start | | | {:+.2} | {:+.2} | {:+.2} | {:+.2} |\n", 100.0 * a.0.base, 100.0 * b.0.base, 100.0 * a.1.base, 100.0 * b.1.base).unwrap();
    let r = &all.last().unwrap().row.report;
    let start = Instant::now();
    for _ in 0..100_000 {
        std::hint::black_box(last.forecast(std::hint::black_box(r)));
    }
    writeln!(out, "{} sets of weights fitted in {:.0} ms; a forecast takes {:.0} ns.", 2 * by.len(), took.as_secs_f64() * 1e3, start.elapsed().as_secs_f64() * 1e4).unwrap();
    match args.get(1) {
        Some(p) => std::fs::write(p, out).unwrap(),
        None => print!("{out}"),
    }
}
