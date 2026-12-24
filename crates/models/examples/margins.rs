//! Which guess of future margins would have been closest? Tries simple rules on every report of the
//! companies in the test data, using only what had been filed by then, and writes what it finds.
//!
//! Run:  cargo run --release -p tieout-models --example margins -- docs/margins.md
#[path = "../tests/common/mod.rs"]
#[allow(dead_code)]
mod common;

use std::collections::BTreeMap;
use std::fmt::Write;

use chrono::{Datelike, NaiveDate};
use tieout_data::{Line, Statements, Template};

const COMPANIES: [&str; 23] = ["AAPL", "BAC", "CAT", "COST", "DAL", "F", "GOOGL", "GS", "HCA", "HD", "JPM", "KO", "MSFT", "NFLX", "NUE", "PFE", "PNC", "SCHW", "UNP", "USB", "WFC", "WMT", "XOM"];
/// Rules are compared on what happened up to this year, and the outcome is confirmed on the years after it.
const EARLY: i32 = 2017;

/// Revenue and profit of a stretch of time.
#[derive(Clone, Copy)]
struct Part(f64, f64);

impl Part {
    fn margin(self) -> f64 {
        self.1 / self.0
    }
    fn less(self, o: Part) -> Part {
        Part(self.0 - o.0, self.1 - o.1)
    }
}

/// One guess: the year it is about, how far ahead or how many quarters in, what happened, and what each rule said.
struct Try {
    year: i32,
    step: usize,
    actual: f64,
    said: Vec<f64>,
}

const YEARLY: [&str; 5] = ["Average of three years (used)", "Last year", "Last year, fading to the average", "Halfway between the two", "Median of five years"];
const REST: [&str; 8] = [
    "Average of three years (used)",
    "Last year",
    "This year so far",
    "Halfway from average to this year so far",
    "Same months last year",
    "Same months, and half the change so far",
    "Same months, and the change so far",
    "Last year, and the change so far",
];

const DECIDED: &str = "## What was decided, 24 December 2026

**Later years keep the three-year average.** Rules that start from last year were closer on the early years, and lost that lead on
the later ones.

**The months left keep it too, for now.** This year so far was the closest rule on the early years, and it stayed closer on average
afterwards. On the later years that lead could still be chance, as the range above shows. It is also the wrong way for a company with a weak last quarter, such as Coca-Cola. The Stub screen shows
the same months of last year beside the forecast, and the ratios for the first year can be typed.

These companies are large and were chosen by hand, their years overlap, and they share the same shocks. The test says little about others.";

struct Tries {
    name: &'static str,
    ahead: Vec<Try>,
    rest: Vec<Try>,
}

fn look(name: &'static str) -> Tries {
    let c = common::company(name);
    let mut dates: Vec<(NaiveDate, bool)> = ["Assets", "NetIncomeLoss", "ProfitLoss"]
        .iter()
        .flat_map(|t| c.facts.tag(t))
        .filter(|f| matches!(&*f.form, "10-K" | "10-Q"))
        .map(|f| (f.filed, &*f.form == "10-K"))
        .collect();
    dates.sort();
    dates.dedup();
    // Each year as first reported, by the day it ended.
    let mut years: BTreeMap<NaiveDate, Part> = BTreeMap::new();
    let mut quarters = vec![];
    for (filed, annual) in dates {
        let Ok(s) = Statements::from_company(&c.as_of(filed), 10) else { continue };
        let profit = if s.template == Template::Bank { Line::PretaxIncome } else { Line::OperatingIncome };
        let part = |col| {
            let get = |l| s.value(l, col).and_then(|v| v.to_string().parse::<f64>().ok());
            Some(Part(get(Line::Revenue).filter(|r| *r > 0.0)?, get(profit)?))
        };
        let last = s.last_annual();
        let end = s.column(last).end;
        if annual {
            if let Some(p) = part(last) {
                years.entry(end).or_insert(p);
            }
        } else if let (Some(now), Some(then)) = (s.year_to_date(), s.prior_year_to_date())
            && s.column(now).end > end
            && let (Some(a), Some(b), Some(whole)) = (part(now), part(then), part(last))
        {
            let quarter = ((s.column(now).end - end).num_days() as f64 / 91.0).round() as usize;
            quarters.push((end, quarter, a, b, whole));
        }
    }
    let after = |end: NaiveDate, n: usize| years.iter().find(|(e, _)| ((**e - end).num_days() as f64 - 365.25 * n as f64).abs() < 15.0).map(|(e, p)| (*e, *p));
    let before = |end: NaiveDate, n: usize| -> Option<Vec<f64>> {
        let v: Vec<f64> = years.range(..=end).rev().take(n).map(|(_, p)| p.margin()).collect();
        (v.len() == n).then_some(v)
    };
    let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;

    let mut out = Tries { name, ahead: vec![], rest: vec![] };
    for (&end, &p) in &years {
        let Some(five) = before(end, 5) else { continue };
        let (last, average) = (p.margin(), mean(&five[..3]));
        for n in 1..=5 {
            if let Some((e, then)) = after(end, n) {
                let fade = last + (average - last) * (n - 1) as f64 / 4.0;
                out.ahead.push(Try { year: e.year(), step: n, actual: then.margin(), said: vec![average, last, fade, (last + average) / 2.0, median(five.clone())] });
            }
        }
    }
    for (end, quarter, now, then, whole) in quarters {
        let (Some((e, year)), Some(three)) = (after(end, 1), before(end, 3)) else { continue };
        let (left, same) = (year.less(now), whole.less(then));
        // A sliver of a year has no margin worth the name.
        if left.0 < 0.05 * year.0 || same.0 < 0.05 * whole.0 {
            continue;
        }
        let (average, so_far, change) = (mean(&three), now.margin(), now.margin() - then.margin());
        let said = vec![average, whole.margin(), so_far, (average + so_far) / 2.0, same.margin(), same.margin() + change / 2.0, same.margin() + change, whole.margin() + change];
        out.rest.push(Try { year: e.year(), step: quarter, actual: left.margin(), said });
    }
    out
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

/// The mean miss of a rule in points of revenue: first within each company, then over companies, so none counts for more.
fn miss(all: &[Tries], of: fn(&Tries) -> &Vec<Try>, rule: usize, keep: &dyn Fn(&Try) -> bool) -> f64 {
    let each: Vec<f64> = all.iter().filter_map(|c| own(of(c), rule, keep)).collect();
    each.iter().sum::<f64>() / each.len() as f64
}

fn own(tries: &[Try], rule: usize, keep: &dyn Fn(&Try) -> bool) -> Option<f64> {
    let v: Vec<f64> = tries.iter().filter(|t| keep(t)).map(|t| 100.0 * (t.said[rule] - t.actual).abs()).collect();
    (!v.is_empty()).then(|| v.iter().sum::<f64>() / v.len() as f64)
}

fn table(out: &mut String, all: &[Tries], of: fn(&Tries) -> &Vec<Try>, rules: &[&str], steps: &[(usize, &str)]) {
    for (title, early) in [(format!("Years up to {EARLY}, on which the rules are compared"), true), (format!("Years after {EARLY}, kept aside to confirm"), false)] {
        let heads: Vec<&str> = steps.iter().map(|s| s.1).collect();
        writeln!(out, "**{title}**\n\n| Rule | {} | Mean | Closer than the average for |\n|---|{}---:|---:|", heads.join(" | "), "---:|".repeat(steps.len())).unwrap();
        for (i, name) in rules.iter().enumerate() {
            let v: Vec<f64> = steps.iter().map(|&(n, _)| miss(all, of, i, &|t| t.step == n && (t.year <= EARLY) == early)).collect();
            let in_era = |t: &Try| (t.year <= EARLY) == early;
            let pairs: Vec<(f64, f64)> = all.iter().filter_map(|c| Some((own(of(c), i, &in_era)?, own(of(c), 0, &in_era)?))).collect();
            let wins = if i == 0 { String::new() } else { format!("{} of {}", pairs.iter().filter(|p| p.0 < p.1).count(), pairs.len()) };
            let cells: Vec<String> = v.iter().map(|x| if x.is_nan() { "none".into() } else { format!("{x:.1}") }).collect();
            let known: Vec<f64> = v.into_iter().filter(|x| !x.is_nan()).collect();
            writeln!(out, "| {name} | {} | {:.2} | {wins} |", cells.join(" | "), known.iter().sum::<f64>() / known.len() as f64).unwrap();
        }
        out.push('\n');
    }
}

/// What the year so far gains on the average, and the range of it over companies drawn again at random.
fn chance(all: &[Tries], early: bool) -> (f64, f64, f64) {
    let keep = |t: &Try| (t.year <= EARLY) == early;
    let gains: Vec<f64> = all.iter().filter_map(|c| Some(own(&c.rest, 0, &keep)? - own(&c.rest, 2, &keep)?)).collect();
    let mut state = 1u64;
    let mut draw = || {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        gains[(state >> 33) as usize % gains.len()]
    };
    let mut means: Vec<f64> = (0..10_000).map(|_| gains.iter().map(|_| draw()).sum::<f64>() / gains.len() as f64).collect();
    means.sort_by(f64::total_cmp);
    (gains.iter().sum::<f64>() / gains.len() as f64, means[500], means[9_499])
}

fn main() {
    let all: Vec<Tries> = std::thread::scope(|s| {
        let jobs: Vec<_> = COMPANIES.map(|t| s.spawn(move || look(t))).into_iter().collect();
        jobs.into_iter().map(|j| j.join().unwrap()).collect()
    });
    let count = |of: fn(&Tries) -> &Vec<Try>| all.iter().map(|c| of(c).len()).sum::<usize>();
    let mut out = format!(
        "# Which margin should a forecast start from?\n\n\
        The forecast takes each cost as its average share of revenue over the last three years. This tests that rule against\n\
        others on the {} companies in the test data. Every guess uses only what had been filed by its day, and is measured\n\
        against the year as first reported. Figures are the mean miss in points of revenue, averaged over companies.\n\
        Banks are measured on pre-tax margin, the others on operating margin.\n\n\
        Written by `cargo run --release -p tieout-models --example margins -- docs/margins.md`.\n\n\
        ## Whole years ahead ({} guesses)\n\n",
        COMPANIES.len(),
        count(|c| &c.ahead)
    );
    table(&mut out, &all, |c| &c.ahead, &YEARLY, &[(1, "1 year"), (2, "2 years"), (3, "3 years"), (4, "4 years"), (5, "5 years")]);
    writeln!(out, "## The months left of a year, after a quarterly report ({} guesses)\n", count(|c| &c.rest)).unwrap();
    table(&mut out, &all, |c| &c.rest, &REST, &[(1, "9 months left"), (2, "6 months left"), (3, "3 months left")]);
    let ko = all.iter().find(|c| c.name == "KO").unwrap();
    out += "## Coca-Cola's fourth quarters\n\n| Year | Actual | Average of three years | This year so far | Same months last year |\n|---|---:|---:|---:|---:|\n";
    for t in ko.rest.iter().filter(|t| t.step == 3) {
        writeln!(out, "| {} | {:.1}% | {:.1}% | {:.1}% | {:.1}% |", t.year, 100.0 * t.actual, 100.0 * t.said[0], 100.0 * t.said[2], 100.0 * t.said[4]).unwrap();
    }
    let (mut average, mut so_far, mut of) = (0, 0, 0);
    for t in ko.rest.iter().filter(|t| t.step == 3) {
        (average, so_far, of) = (average + usize::from(t.said[0] > t.actual), so_far + usize::from(t.said[2] > t.actual), of + 1);
    }
    writeln!(out, "\nThe average was too high in {average} of {of} years, and the year so far in {so_far}.\n\n## Could it be chance?\n").unwrap();
    writeln!(out, "How much closer this year so far came than the average, in points, for the months left. The range holds nine of ten\nresults when the companies are drawn again at random, 10,000 times.\n").unwrap();
    for early in [true, false] {
        let (gain, lo, hi) = chance(&all, early);
        writeln!(out, "- Years {} {EARLY}: {gain:.1}, from {lo:.1} to {hi:.1}", if early { "up to" } else { "after" }).unwrap();
    }
    writeln!(out, "\n{DECIDED}").unwrap();
    match std::env::args().nth(1) {
        Some(p) => std::fs::write(p, out).unwrap(),
        None => print!("{out}"),
    }
}
