//! How wrong default forecasts tend to be: one made from each past annual report, with
//! nothing that was not public on the day it was filed, against what was later reported.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use tieout_data::market::{Curve, MarketInputs, Observed};
use tieout_data::{Company, Line, Statements, Template, yields};

use crate::company::{CompanyModel, Options};

/// A forecast, a guess of no change, and what was first reported.
#[derive(Clone, Copy, Debug)]
pub struct Trio {
    pub forecast: f64,
    pub rolling: f64,
    pub same: f64,
    pub actual: f64,
    /// The 5th and 95th percentiles of the simulation made at the time.
    pub band: (f64, f64),
}

impl Trio {
    pub fn inside(&self) -> bool {
        self.band.0 <= self.actual && self.actual <= self.band.1
    }
}

/// One forecast year of one old report.
#[derive(Clone, Copy, Debug)]
pub struct Point {
    /// Fiscal year of the report the forecast was made from.
    pub from: i32,
    pub year: i32,
    /// Years ahead.
    pub ahead: usize,
    pub revenue: Trio,
    /// Profit as a share of revenue.
    pub margin: Trio,
}

#[derive(Clone, Debug)]
pub struct Vintage {
    pub year: i32,
    pub filed: NaiveDate,
    /// Revenue and margin of the year reported.
    pub revenue: f64,
    pub margin: f64,
    pub points: Vec<Point>,
}

/// Errors of every forecast made the same number of years ahead.
#[derive(Clone, Debug)]
pub struct Horizon {
    pub ahead: usize,
    pub count: usize,
    pub revenue: Errors,
    pub margin: Errors,
}

/// Revenue errors are a share of the actual figure; margin errors are points of revenue.
#[derive(Clone, Copy, Debug)]
pub struct Errors {
    /// Median error with its sign: above zero, forecasts were too high.
    pub bias: f64,
    /// Median size of the error, and the same for a guess of no change.
    pub typical: f64,
    pub same: f64,
    /// Share of results inside the simulated 5–95% band. An honest band holds about 90%.
    pub inside: f64,
    pub rolling: f64,
    pub width: f64,
    pub interval_score: f64,
    pub holdout_miss: f64,
    pub training_count: usize,
}

#[derive(Clone, Debug)]
pub struct Hindcast {
    /// What margin is measured on.
    pub profit: &'static str,
    /// Oldest first; the latest report has no results yet.
    pub vintages: Vec<Vintage>,
    pub horizons: Vec<Horizon>,
    /// Reports that could not be used.
    pub skipped: usize,
}

const TRIALS: usize = 2_000;
/// Years ahead that are checked.
const FURTHEST: usize = 5;

pub(crate) fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    match v.len() {
        0 => f64::NAN,
        n if n % 2 == 1 => v[n / 2],
        n => (v[n / 2 - 1] + v[n / 2]) / 2.0,
    }
}

/// A report as it stood on its filing day, and the default forecast made from it.
struct Old {
    end: NaiveDate,
    filed: NaiveDate,
    revenue: f64,
    margin: f64,
    /// Forecast revenue, margin and their bands, for each year ahead.
    ahead: Vec<(f64, f64, (f64, f64), (f64, f64))>,
}

/// The fiscal year that ended on `end`, counted back from one whose number is known. Companies
/// number their years in their own ways, and a year of whole weeks ends on a different date
/// each time; counting never repeats or skips one.
pub fn fiscal_year(known: i32, its_end: NaiveDate, end: NaiveDate) -> i32 {
    known - ((its_end - end).num_days() as f64 / 365.25).round() as i32
}

fn look_back(c: &Company, filed: NaiveDate) -> Option<Old> {
    let then = c.as_of(filed);
    let s = Statements::from_company(&then, 10).ok()?;
    let profit = profit_line(&s);
    let last = s.last_annual();
    let get = |l: Line| s.value(l, last).and_then(|v| v.to_string().parse::<f64>().ok());
    let (revenue, earned) = (get(Line::Revenue)?, get(profit)?);
    let (date, y) = yields::ten_year(filed)?;
    let curve = Curve { date, points: vec![(10.0, y)] };
    let market = MarketInputs { curve: Some(Observed { value: curve, source: "US Treasury daily par yields".into(), as_of: Some(date), stale: false }), ..Default::default() };
    let m = CompanyModel::build(&then, &s, &market, &Options::default()).ok()?;
    let cells: Vec<_> = m.forecast_labels.iter().take(FURTHEST).flat_map(|p| [Line::Revenue, profit].map(|l| m.model.find(&format!("{}.{p}", l.key())))).collect::<Option<_>>()?;
    let drawn = m.simulate_cells(&m.start, &cells, TRIALS, 1);
    let band = |f: &dyn Fn(&[f64]) -> f64| {
        let mut v: Vec<f64> = drawn.chunks(cells.len()).map(f).filter(|x| x.is_finite()).collect();
        v.sort_by(f64::total_cmp);
        if v.is_empty() { (f64::NAN, f64::NAN) } else { (v[v.len() / 20], v[v.len() - 1 - v.len() / 20]) }
    };
    let ahead = (0..cells.len() / 2)
        .map(|i| {
            let (r, e) = (m.model.get(&m.start, cells[2 * i]), m.model.get(&m.start, cells[2 * i + 1]));
            (r, e / r, band(&|t| t[2 * i]), band(&|t| t[2 * i + 1] / t[2 * i]))
        })
        .collect();
    Some(Old { end: s.column(last).end, filed, revenue, margin: earned / revenue, ahead })
}

fn profit_line(s: &Statements) -> Line {
    if s.template == Template::Bank { Line::PretaxIncome } else { Line::OperatingIncome }
}

impl Hindcast {
    /// Needs at least three forecasts that can be checked.
    pub fn new(c: &Company) -> Result<Hindcast, String> {
        let s = Statements::from_company(c, 10).map_err(|e| e.to_string())?;
        if let Some(why) = s.template.unsupported() {
            return Err(why.to_string());
        }
        let mut dates: Vec<NaiveDate> = ["Assets", "NetIncomeLoss", "ProfitLoss"].iter().flat_map(|t| c.facts.tag(t)).filter(|f| &*f.form == "10-K").map(|f| f.filed).collect();
        dates.sort();
        dates.dedup();
        let next = std::sync::atomic::AtomicUsize::new(0);
        let workers = std::thread::available_parallelism().map_or(1, |n| n.get()).min(dates.len()).max(1);
        let found: Vec<(usize, Option<Old>)> = std::thread::scope(|scope| {
            let jobs: Vec<_> = (0..workers)
                .map(|_| {
                    scope.spawn(|| {
                        let mut mine = vec![];
                        while let Some(&d) = dates.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                            mine.push((dates.iter().position(|x| *x == d).unwrap(), look_back(c, d)));
                        }
                        mine
                    })
                })
                .collect();
            jobs.into_iter().flat_map(|j| j.join().unwrap_or_default()).collect()
        });
        let last = s.column(s.last_annual());
        let mut skipped = dates.len() - found.len();
        // The first report of each year; a later one restates it.
        let mut old: BTreeMap<i32, (usize, Old)> = BTreeMap::new();
        for (i, o) in found {
            match o {
                None => skipped += 1,
                Some(o) => {
                    let year = fiscal_year(last.fiscal_year, last.end, o.end);
                    if old.get(&year).is_none_or(|x| i < x.0) {
                        old.insert(year, (i, o));
                    }
                }
            }
        }
        let vintages: Vec<Vintage> = old
            .iter()
            .map(|(&from, (_, o))| {
                let recent: Vec<_> = old.range(..=from).rev().filter(|(_, (_, x))| x.filed <= o.filed).take(3).map(|(_, (_, x))| x).collect();
                let rolling = median(recent.iter().map(|x| x.margin).collect());
                let growth = if recent.len() > 1 {
                    median(recent.windows(2).filter_map(|w| (w[1].revenue > 0.).then_some(w[0].revenue / w[1].revenue)).collect())
                } else {
                    1.
                };
                let points = o.ahead.iter().enumerate().filter_map(|(i, &(revenue, margin, by_revenue, by_margin))| {
                    let year = from + 1 + i as i32;
                    let (_, now) = old.get(&year)?;
                    Some(Point {
                        from,
                        year,
                        ahead: i + 1,
                        revenue: Trio {
                            forecast: revenue,
                            rolling: o.revenue * growth.powi(i as i32 + 1),
                            same: o.revenue,
                            actual: now.revenue,
                            band: by_revenue,
                        },
                        margin: Trio { forecast: margin, rolling, same: o.margin, actual: now.margin, band: by_margin },
                    })
                });
                Vintage { year: from, filed: o.filed, revenue: o.revenue, margin: o.margin, points: points.collect() }
            })
            .collect();
        let horizons: Vec<Horizon> = (1..=FURTHEST)
            .map(|ahead| {
                let p: Vec<&Point> = vintages.iter().flat_map(|v| &v.points).filter(|p| p.ahead == ahead).collect();
                let errors = |of: &dyn Fn(&Point) -> Trio, share: bool| {
                    let miss = |x: f64, t: Trio| if share { x / t.actual - 1.0 } else { x - t.actual };
                    let all = |f: &dyn Fn(Trio) -> f64| median(p.iter().map(|p| f(of(p))).collect());
                    let train = p.len().saturating_sub(3);
                    let scale = |t: Trio| if share { t.actual.abs() } else { 1. };
                    Errors {
                        training_count: train,
                        holdout_miss: median(
                            p[train..]
                                .iter()
                                .map(|x| {
                                    let t = of(x);
                                    miss(t.forecast, t).abs()
                                })
                                .collect(),
                        ),
                        rolling: all(&|t| miss(t.rolling, t).abs()),
                        width: all(&|t| (t.band.1 - t.band.0) / scale(t)),
                        interval_score: all(&|t| {
                            let (a, b) = t.band;
                            (b - a + 20. * ((a - t.actual).max(0.) + (t.actual - b).max(0.))) / scale(t)
                        }),
                        bias: all(&|t| miss(t.forecast, t)),
                        typical: all(&|t| miss(t.forecast, t).abs()),
                        same: all(&|t| miss(t.same, t).abs()),
                        inside: p.iter().filter(|p| of(p).inside()).count() as f64 / p.len() as f64,
                    }
                };
                Horizon { ahead, count: p.len(), revenue: errors(&|p| p.revenue, true), margin: errors(&|p| p.margin, false) }
            })
            .filter(|h| h.count > 0)
            .collect();
        let checked = horizons.first().map_or(0, |h| h.count);
        if checked < 3 {
            return Err(format!("Only {checked} of its past forecasts can be checked against a later annual report, and fewer than three say little"));
        }
        let profit = if s.template == Template::Bank { "Pre-tax margin" } else { "Operating margin" };
        Ok(Hindcast { profit, vintages, horizons, skipped })
    }
}
