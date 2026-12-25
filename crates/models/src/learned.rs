//! A forecaster of sales and margin that learned from many companies' past annual reports.
//!
//! It is a straight line per year ahead: what a company looked like on the day it filed, times
//! weights that can be read. Each set of weights has a date and was fitted only on results
//! filed by then, so an old report is never judged with later knowledge.

use std::sync::LazyLock;

use chrono::NaiveDate;
use tieout_data::{Col, Line, Statements};

/// Years ahead that are forecast.
pub const AHEAD: usize = 5;
/// Years of sales and profit a forecast looks at, the latest first.
pub const YEARS: usize = 4;

/// What a company's latest annual report says, in dollars.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Report {
    pub end: NaiveDate,
    /// Latest year first. A year the filings do not give is NaN.
    pub revenue: [f64; YEARS],
    pub profit: [f64; YEARS],
    /// Capital expenditure, depreciation and amortization, research and development, and the price of businesses bought.
    pub capex: f64,
    pub depreciation: f64,
    pub research: f64,
    pub bought: f64,
}

impl Report {
    /// `None` without sales or operating profit in the latest year.
    pub fn read(s: &Statements) -> Option<Report> {
        let last = s.last_annual();
        let get = |l: Line, c: Col| s.value(l, c).and_then(|v| v.to_string().parse::<f64>().ok());
        let years: Vec<Col> = s.annual().rev().take(YEARS).collect();
        let of = |l: Line| std::array::from_fn(|i| years.get(i).and_then(|&c| get(l, c)).unwrap_or(f64::NAN));
        let spent = |l: Line| get(l, last).map_or(0.0, f64::abs);
        let r = Report {
            end: s.column(last).end,
            revenue: of(Line::Revenue),
            profit: of(Line::OperatingIncome),
            capex: spent(Line::Capex),
            depreciation: spent(Line::Depreciation),
            research: spent(Line::ResearchDevelopment),
            bought: spent(Line::Acquisitions),
        };
        (r.revenue[0] > 0.0 && r.profit[0].is_finite()).then_some(r)
    }

    pub fn margin(&self, year: usize) -> f64 {
        self.profit[year] / self.revenue[year]
    }

    /// The signals, each held to a range so that one odd year cannot carry a forecast away.
    /// `None` without three years of sales and profit.
    pub fn signals(&self) -> Option<[f64; SIGNALS.len()]> {
        let known = |i: usize| self.revenue[i] > 0.0 && self.profit[i].is_finite();
        if !(0..3).all(known) {
            return None;
        }
        let grew = |n: usize| (self.revenue[0] / self.revenue[n]).ln() / n as f64;
        let longest = if self.revenue[3] > 0.0 { 3 } else { 2 };
        let (now, before) = (self.margin(0), self.margin(1));
        let usual = (now + before + self.margin(2)) / 3.0;
        let share = |x: f64| x / self.revenue[0];
        let v = [
            grew(1).clamp(-0.5, 0.5),
            grew(longest).clamp(-0.3, 0.3),
            now.clamp(-0.5, 0.6),
            (now - usual).clamp(-0.2, 0.2),
            (now - before).clamp(-0.2, 0.2),
            (self.revenue[0] / 1e9).ln().clamp(-3.0, 6.0),
            share(self.capex).clamp(0.0, 0.5),
            share(self.capex - self.depreciation).clamp(-0.3, 0.3),
            share(self.research).clamp(0.0, 0.4),
            share(self.bought).clamp(0.0, 0.5),
        ];
        v.iter().all(|x| x.is_finite()).then_some(v)
    }
}

pub const SIGNALS: [&str; 10] = [
    "Growth last year",
    "Growth a year, last three years",
    "Operating margin",
    "Margin above its three-year average",
    "Margin gained last year",
    "Size: log of sales in $ billions",
    "Capital expenditure ÷ sales",
    "Capital expenditure beyond depreciation ÷ sales",
    "Research and development ÷ sales",
    "Spent on acquisitions ÷ sales",
];

/// One line fitted to many reports. Signals are measured from their mean, in standard deviations.
#[derive(Clone, Debug, PartialEq)]
pub struct Fit {
    pub base: f64,
    pub mean: [f64; SIGNALS.len()],
    pub spread: [f64; SIGNALS.len()],
    pub weight: [f64; SIGNALS.len()],
}

/// What a fit makes least: squared misses, or plain misses, which odd years sway less.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Loss {
    Squared,
    Plain,
}

impl Fit {
    /// Ridge regression. `pull` draws the weights to nothing, as a share of the weight of the data.
    /// `None` with fewer than ten examples per signal.
    pub fn new(x: &[[f64; SIGNALS.len()]], y: &[f64], pull: f64, loss: Loss) -> Option<Fit> {
        const N: usize = SIGNALS.len();
        assert_eq!(x.len(), y.len());
        if x.len() < 10 * N {
            return None;
        }
        let n = x.len() as f64;
        let mean: [f64; N] = std::array::from_fn(|j| x.iter().map(|r| r[j]).sum::<f64>() / n);
        let spread: [f64; N] = std::array::from_fn(|j| (x.iter().map(|r| (r[j] - mean[j]).powi(2)).sum::<f64>() / n).sqrt());
        let z: Vec<[f64; N]> = x.iter().map(|r| std::array::from_fn(|j| if spread[j] > 1e-12 { (r[j] - mean[j]) / spread[j] } else { 0.0 })).collect();
        let mut fit = Fit { base: 0.0, mean, spread, weight: [0.0; N] };
        let mut count = vec![1.0; y.len()];
        // Plain misses are made least by counting each example less the further off it is, over and over.
        for _ in 0..if loss == Loss::Plain { 60 } else { 1 } {
            let mut a = [[0.0; N + 1]; N + 1];
            let mut b = [0.0; N + 1];
            for ((r, &t), &c) in z.iter().zip(y).zip(&count) {
                let full: [f64; N + 1] = std::array::from_fn(|j| if j == N { 1.0 } else { r[j] });
                for i in 0..=N {
                    for j in 0..=i {
                        a[i][j] += c * full[i] * full[j];
                    }
                    b[i] += c * full[i] * t;
                }
            }
            let total: f64 = count.iter().sum();
            for (j, row) in a.iter_mut().enumerate().take(N) {
                row[j] += (pull + 1e-9) * total;
            }
            let w = solve(a, b)?;
            fit.weight = std::array::from_fn(|j| w[j]);
            fit.base = w[N];
            for ((r, &t), c) in z.iter().zip(y).zip(&mut count) {
                let said = fit.base + r.iter().zip(&fit.weight).map(|(a, b)| a * b).sum::<f64>();
                *c = 1.0 / (t - said).abs().max(1e-3);
            }
        }
        Some(fit)
    }

    /// The part of the answer each signal is behind.
    pub fn parts(&self, x: &[f64; SIGNALS.len()]) -> [f64; SIGNALS.len()] {
        std::array::from_fn(|j| if self.spread[j] > 1e-12 { self.weight[j] * (x[j] - self.mean[j]) / self.spread[j] } else { 0.0 })
    }

    pub fn at(&self, x: &[f64; SIGNALS.len()]) -> f64 {
        self.base + self.parts(x).iter().sum::<f64>()
    }
}

/// Solves a symmetric system, given its lower half, by Cholesky's method.
fn solve<const M: usize>(mut a: [[f64; M]; M], mut b: [f64; M]) -> Option<[f64; M]> {
    for i in 0..M {
        for j in 0..=i {
            let s = a[i][j] - (0..j).map(|k| a[i][k] * a[j][k]).sum::<f64>();
            if i == j {
                if s <= 0.0 || !s.is_finite() {
                    return None;
                }
                a[i][i] = s.sqrt();
            } else {
                a[i][j] = s / a[j][j];
            }
        }
        b[i] = (b[i] - (0..i).map(|k| a[i][k] * b[k]).sum::<f64>()) / a[i][i];
    }
    for i in (0..M).rev() {
        b[i] = (b[i] - (i + 1..M).map(|k| a[k][i] * b[k]).sum::<f64>()) / a[i][i];
    }
    Some(b)
}

/// A year ahead: sales as the log of their ratio to the latest year's, and operating margin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ahead {
    pub growth: f64,
    pub margin: f64,
}

/// Every line fitted on what had been filed by one day.
#[derive(Clone, Debug, PartialEq)]
pub struct Learned {
    pub until: NaiveDate,
    /// For each year ahead: growth since the report, and margin gained since it.
    pub fits: Vec<(Fit, Fit)>,
}

impl Learned {
    /// Forecasts as many years as had been learned by then, five at most.
    ///
    /// Each year ahead is fitted alone, so growth from one year to the next would jump about. The path
    /// is the one with a steady change in yearly growth that comes closest to all of them.
    pub fn forecast(&self, r: &Report) -> Option<Vec<Ahead>> {
        let x = r.signals()?;
        let total: Vec<f64> = self.fits.iter().map(|f| f.0.at(&x)).collect();
        // Total growth after n years is n times the first year's, and n(n-1)/2 times the yearly change.
        let terms = |i: usize| ((i + 1) as f64, (i * (i + 1)) as f64 / 2.0);
        let sum = |f: &dyn Fn(usize) -> f64| (0..total.len()).map(f).sum::<f64>();
        let (aa, ab, bb) = (sum(&|i| terms(i).0.powi(2)), sum(&|i| terms(i).0 * terms(i).1), sum(&|i| terms(i).1.powi(2)));
        let (at, bt) = (sum(&|i| terms(i).0 * total[i]), sum(&|i| terms(i).1 * total[i]));
        let (first, change) = if total.len() < 3 { (at / aa, 0.0) } else { ((at * bb - bt * ab) / (aa * bb - ab * ab), (bt * aa - at * ab) / (aa * bb - ab * ab)) };
        Some(self.fits.iter().enumerate().map(|(i, f)| Ahead { growth: first * terms(i).0 + change * terms(i).1, margin: r.margin(0) + f.1.at(&x) }).collect())
    }
}

/// Sets of weights as text: one line for each fit, its day, years ahead, what it forecasts, then its numbers.
pub fn write(all: &[Learned]) -> String {
    let mut out = String::from("# Written by the example `train`. Do not edit.\n# until\tahead\tof\tbase\tmean of each signal\tspread of each\tweight of each\n");
    for l in all {
        for (i, (g, m)) in l.fits.iter().enumerate() {
            for (of, f) in [("growth", g), ("margin", m)] {
                let numbers: Vec<String> = [f.base].iter().chain(&f.mean).chain(&f.spread).chain(&f.weight).map(|x| format!("{x:.5e}")).collect();
                out += &format!("{}\t{}\t{of}\t{}\n", l.until, i + 1, numbers.join("\t"));
            }
        }
    }
    out
}

/// Reads what [`write`] wrote. `None` if it is anything else.
pub fn read(text: &str) -> Option<Vec<Learned>> {
    let mut all: Vec<Learned> = vec![];
    let mut lines = text.lines().filter(|l| !l.starts_with('#'));
    while let Some(first) = lines.next() {
        let fit = |line: &str, of: &str| -> Option<(NaiveDate, usize, Fit)> {
            let f: Vec<&str> = line.split('\t').collect();
            let n: Vec<f64> = f.get(3..)?.iter().map(|x| x.parse().ok()).collect::<Option<_>>()?;
            const N: usize = SIGNALS.len();
            let part = |k: usize| std::array::from_fn(|j| n[1 + k * N + j]);
            (f[2] == of && n.len() == 1 + 3 * N).then(|| Some((f[0].parse().ok()?, f[1].parse().ok()?, Fit { base: n[0], mean: part(0), spread: part(1), weight: part(2) })))?
        };
        let ((until, ahead, growth), (same, again, margin)) = (fit(first, "growth")?, fit(lines.next()?, "margin")?);
        if (until, ahead) != (same, again) {
            return None;
        }
        if ahead == 1 {
            all.push(Learned { until, fits: vec![] });
        }
        let l = all.last_mut().filter(|l| l.until == until && l.fits.len() + 1 == ahead)?;
        l.fits.push((growth, margin));
    }
    Some(all)
}

/// The weights known on a day: the latest that rest only on results filed by then.
pub fn known(on: NaiveDate) -> Option<&'static Learned> {
    static ALL: LazyLock<Vec<Learned>> = LazyLock::new(|| read(include_str!("learned.tsv")).expect("the weights shipped with the app can be read"));
    ALL.iter().rev().find(|l| l.until < on)
}
