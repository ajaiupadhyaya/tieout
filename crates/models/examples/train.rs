//! Trains the forecaster of sales and margin, and scores it on years it has not seen.
//!
//! The rule was set before the kept years were scored: a learned forecast, of sales or of margin, becomes a default
//! only if on reports filed after 2018 it is closer on average than both the defaults and a guess of no change,
//! by more than chance explains, and closer for most companies.
//!
//! Run:  cargo run --release -p tieout-models --example train -- crates/models/data/panel.tsv.gz docs/forecaster.md crates/models/src/learned.tsv
use std::collections::BTreeMap;
use std::fmt::Write;
use std::io::Read;
use std::time::Instant;

use chrono::{Datelike, NaiveDate};
use tieout_models::{Defaults, Hindcast};
use tieout_models::learned::{AHEAD, Ahead, Learned, Loss, SIGNALS};

#[path = "panel/mod.rs"]
#[allow(dead_code)]
mod panel;
#[path = "../tests/common/mod.rs"]
#[allow(dead_code)]
mod common;
use panel::{Case, cases, day, learn};

/// Everything is chosen on results filed by the end of this year. Reports filed later are only scored.
const CHOSEN_BY: i32 = 2018;
/// The most one forecast can count for. A few filings are read wrongly, such as sales of 107 for a railroad that
/// sells 24,000, and a few companies collapse. Without a limit those few decide every mean of margins.
const MOST: [f64; 2] = [100.0, 50.0];
const PULLS: [f64; 5] = [0.01, 0.1, 0.3, 1.0, 3.0];

/// How far four forecasts of one year of one company were off: sales as the size of the log of forecast over actual, margin in points.
struct Miss {
    cik: u64,
    /// Sales in the report the forecast was made from.
    size: f64,
    /// Operating margin in that report, as a share.
    was: f64,
    year: i32,
    ahead: usize,
    sales: [f64; WHO.len()],
    margin: [f64; WHO.len()],
}

const SIZES: [(&str, f64, f64); 4] = [("Under $2 billion", 0.0, 2e9), ("$2 to 10 billion", 2e9, 10e9), ("$10 to 40 billion", 10e9, 40e9), ("$40 billion and over", 40e9, f64::INFINITY)];
const MARGINS: [(&str, f64, f64); 4] = [("A loss", f64::NEG_INFINITY, 0.0), ("Up to 10%", 0.0, 0.1), ("10 to 25%", 0.1, 0.25), ("Over 25%", 0.25, f64::INFINITY)];
const WHO: [&str; 4] = ["No change", "Tieout's defaults", "The typical company", "Learned"];
const LEARNED: usize = 3;

/// Scores reports filed in these years, each with what had been learned by the end of the year before.
fn score(all: &[Case], years: std::ops::RangeInclusive<i32>, results_by: NaiveDate, by_year: &BTreeMap<i32, [Learned; 2]>, most: [f64; 2]) -> Vec<Miss> {
    let mut out = vec![];
    for c in all.iter().filter(|c| years.contains(&c.row.filed.year())) {
        let Some([typical, learned]) = by_year.get(&(c.row.filed.year() - 1)) else { continue };
        let (t, l) = (typical.forecast(&c.row.report).unwrap(), learned.forecast(&c.row.report).unwrap());
        for (i, ((t, l), after)) in t.iter().zip(&l).zip(&c.after).enumerate() {
            let Some((filed, actual)) = after.filter(|a| a.0 <= results_by) else { continue };
            let said = [Ahead { growth: 0.0, margin: c.row.report.margin(0) }, c.row.default[i], *t, *l];
            out.push(Miss { cik: c.row.cik, size: c.row.report.revenue[0], was: c.row.report.margin(0), year: filed.year(), ahead: i + 1, sales: said.map(|s| (100.0 * (s.growth - actual.growth).abs()).min(most[0])), margin: said.map(|s| (100.0 * (s.margin - actual.margin).abs()).min(most[1])) });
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

const HOW: &str = "Written by `cargo run --release -p tieout-models --example train -- crates/models/data/panel.tsv.gz docs/forecaster.md crates/models/src/learned.tsv`.
The reports were gathered by the example `gather`.

- **Companies.** The 1,500 with the most assets on SEC's lists for the end of 2010, 2013, 2016, 2019 and 2022, without banks, insurers and
  REITs. Taking them from today's list would leave out those that failed or were bought. A company counts from the first list it is on.
- **Only what was public.** Every report is read as it stood on its filing day, results are as first reported, and each forecast uses weights
  fitted on results filed before its year began.
- **Years kept aside.** How to learn was chosen on results filed by the end of 2018. Reports filed later are only scored.
- **Scored.** Companies with sales of $250 million or more at the time. The mean miss is taken within each company first, so none counts for more.
  Sales misses are the log of forecast over actual, which treats twice and half alike.
- **The rule, set before the kept years were scored.** It may become the default only if it is closer on average than both the usual defaults and
  no change, by more than chance explains, and closer for most companies.

Three things were changed after the first look at the kept years, and none of them turned the result. One forecast now counts for at most 100% on sales
and 50 points on margin, because a few filings are read wrongly and those few decided the mean of margins; without the limit the learned forecast
was ahead of the defaults by 3.3% and 7.1 points. Yearly growth now follows a steady path, because years fitted apart jumped about. The tables by size and margin were added.";

const DECIDED: &str = "## What was decided

**It passes the rule, on sales and on margin, and it is a switch for now, not the default.** Three things speak for a person deciding:

- It changes every valuation, mostly down, because it expects high margins and fast growth to fade.
- On the 16 companies in the test data it was worse than the defaults on average, on both measures. Those were picked by hand among today's successful
  companies, for which fading is the wrong guess more often. That is a small and favourable sample, but it is what the app ships with.
- The peers saved with the app were forecast with the usual defaults and would have to be fetched again.

**What it does not show.** On sales it is no better than one growth path for everyone, \"the typical company\". What helps there is not carrying the past
three years forward, rather than the signals. On margin the signals do help, by about half a point, but the median miss is no smaller than that
of no change: the gain is in the large misses. Companies that were bought or failed have no later report to be scored on, for any of the forecasts.
Years overlap and share the same shocks, so the ranges are narrower than they should be.

Months left of a part-reported year keep their usual defaults, because only whole years were tested. Banks are not covered.";

/// The same comparison made by the app's hindcast, with the whole model around the forecast.
fn in_the_app(out: &mut String) {
    writeln!(out, "\n## In the app\n\nThe hindcast of the 16 companies in the test data, through the whole model, for reports filed after {CHOSEN_BY}. Mean miss of each.\n\n| | Sales: no change | Defaults | Learned | Margin: no change | Defaults | Learned |\n|---|{}", "---:|".repeat(6)).unwrap();
    let mut all = vec![];
    for t in common::INDUSTRIAL {
        let c = common::company(t);
        let [usual, learned] = [Defaults::Averages, Defaults::Learned].map(|d| {
            let h = Hindcast::with(&c, d).unwrap();
            let points: Vec<_> = h.vintages.iter().filter(|v| v.filed > day(CHOSEN_BY)).flat_map(|v| v.points.clone()).collect();
            let mean = |f: &dyn Fn(&tieout_models::Point) -> f64| 100.0 * points.iter().map(f).sum::<f64>() / points.len() as f64;
            let sales = |said: f64, actual: f64| (said / actual).ln().abs();
            [mean(&|p| sales(p.revenue.same, p.revenue.actual)), mean(&|p| sales(p.revenue.forecast, p.revenue.actual)), mean(&|p| (p.margin.same - p.margin.actual).abs()), mean(&|p| (p.margin.forecast - p.margin.actual).abs())]
        });
        let row = [usual[0], usual[1], learned[1], usual[2], usual[3], learned[3]];
        writeln!(out, "| {t} | {} |", row.map(|x| format!("{x:.1}")).join(" | ")).unwrap();
        all.push(row);
    }
    let mean: [f64; 6] = std::array::from_fn(|k| all.iter().map(|r| r[k]).sum::<f64>() / all.len() as f64);
    let closer = |a: usize, b: usize| all.iter().filter(|r| r[a] < r[b]).count();
    writeln!(out, "| **Mean** | {} |\n\nLearned was closer than the defaults on sales for {} of {}, and on margin for {}.\n", mean.map(|x| format!("{x:.1}")).join(" | "), closer(2, 1), all.len(), closer(5, 4)).unwrap();
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut text = String::new();
    flate2::read::GzDecoder::new(std::fs::File::open(&args[0]).unwrap()).read_to_string(&mut text).unwrap();
    let rows = panel::read(&text);
    let all = cases(&rows);
    let newest = all.iter().map(|c| c.row.filed.year()).max().unwrap();
    let companies: std::collections::BTreeSet<u64> = rows.iter().map(|r| r.cik).collect();
    let mut out = format!(
        "# Can the forecast learn from other companies?\n\n\
        Tieout's usual defaults carry a company's own last three years forward. This tests a forecaster that learned from {} annual\n\
        reports of {} companies what tends to follow a report like the latest one. It is ten signals times ten weights for each year ahead,\n\
        so every forecast can be taken apart. Use it with `--learned`.\n\n{HOW}\n\n",
        rows.len(),
        companies.len()
    );

    // Choosing how to learn, with results filed by the end of CHOSEN_BY and nothing else.
    let start = Instant::now();
    let typical = |y: i32| learn(&all, day(y), 1e9, Loss::Plain);
    let typicals: BTreeMap<i32, Learned> = (2012..CHOSEN_BY).map(|y| (y, typical(y))).collect();
    let mut tried = vec![];
    for loss in [Loss::Squared, Loss::Plain] {
        for pull in PULLS {
            let by: BTreeMap<i32, [Learned; 2]> = (2012..CHOSEN_BY).map(|y| (y, [typicals[&y].clone(), learn(&all, day(y), pull, loss)])).collect();
            let m = score(&all, 2013..=CHOSEN_BY, day(CHOSEN_BY), &by, MOST);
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
    let kept = score(&all, CHOSEN_BY + 1..=newest, day(9999), &by, MOST);
    let frozen: BTreeMap<i32, [Learned; 2]> = by.keys().map(|&y| (y, by[&CHOSEN_BY].clone())).collect();
    let still = score(&all, CHOSEN_BY + 1..=newest, day(9999), &frozen, MOST);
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
        type Of = fn(&Miss) -> f64;
        for (title, bands, by) in [("Sales at the time", SIZES, (|m| m.size) as Of), ("Margin at the time", MARGINS, |m| m.was)] {
            writeln!(out, "\n| {title} | {} | Closer than the defaults for | Than no change for |\n|---|{}---:|---:|", WHO.join(" | "), "---:|".repeat(WHO.len())).unwrap();
            for (what, from, to) in bands {
                let each = own(kept.iter().filter(|m| (from..to).contains(&by(m))), of);
                let closer = |other: usize| each.iter().filter(|x| x[LEARNED] < x[other]).count();
                writeln!(out, "| {what} | {} | {} of {} | {} |", mean(&each).map(|x| format!("{x:.2}")).join(" | "), closer(1), each.len(), closer(0)).unwrap();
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
    writeln!(out, "{} sets of weights fitted in {:.0} ms; a forecast takes {:.0} ns, on a cloud machine with four cores.", 2 * by.len(), took.as_secs_f64() * 1e3, start.elapsed().as_secs_f64() * 1e4).unwrap();
    if let Some(p) = args.get(2) {
        // For each year the app may look back to, only what was known at its start.
        let sets: Vec<Learned> = (2011..newest).map(|y| learn(&all, day(y), pull, loss)).filter(|l| !l.fits.is_empty()).collect();
        std::fs::write(p, tieout_models::learned::write(&sets)).unwrap();
    }
    in_the_app(&mut out);
    writeln!(out, "{DECIDED}").unwrap();
    match args.get(1) {
        Some(p) => std::fs::write(p, out).unwrap(),
        None => print!("{out}"),
    }
}
