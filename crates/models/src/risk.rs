//! Simulation: the whole linked model run many times, with growth, margins and the
//! discount rate drawn from how much they have varied.

use tieout_data::Line;
use tieout_engine::{CellId, State, Unit};

use crate::company::{CompanyModel, Work};

/// How much a company's growth and margin have varied from year to year.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spread {
    /// Standard deviations of yearly growth and of the margin.
    pub growth: f64,
    pub margin: f64,
    /// Share of a year's departure from the average margin that is left a year later.
    pub keep: f64,
    /// Correlation of growth with the new part of the margin's departure.
    pub link: f64,
}

/// Fits a [`Spread`] to yearly figures. The lists end in the same year; `None` with fewer than three.
pub fn spread_of(growth: &[f64], margin: &[f64]) -> Option<Spread> {
    let parts = |v: &[f64]| -> Option<(Vec<f64>, f64)> {
        let mean = v.iter().sum::<f64>() / v.len() as f64;
        let d: Vec<f64> = v.iter().map(|x| x - mean).collect();
        let sd = (d.iter().map(|x| x * x).sum::<f64>() / (v.len().max(2) - 1) as f64).sqrt();
        (v.len() >= 3).then_some((d, sd))
    };
    let ((g, growth), (m, margin)) = (parts(growth)?, parts(margin)?);
    let square: f64 = m.iter().map(|x| x * x).sum();
    let keep = if square > 0.0 { (m.windows(2).map(|w| w[0] * w[1]).sum::<f64>() / square).clamp(0.0, 0.9) } else { 0.0 };
    let new: Vec<f64> = m.windows(2).map(|w| w[1] - keep * w[0]).collect();
    let n = new.len().min(g.len());
    let link = correlation(&g[g.len() - n..], &new[new.len() - n..]).clamp(-0.9, 0.9);
    Some(Spread { growth, margin, keep, link })
}

fn correlation(a: &[f64], b: &[f64]) -> f64 {
    let n = a.len() as f64;
    let (ma, mb) = (a.iter().sum::<f64>() / n, b.iter().sum::<f64>() / n);
    let (mut ab, mut aa, mut bb) = (0.0, 0.0, 0.0);
    for (x, y) in a.iter().zip(b) {
        ab += (x - ma) * (y - mb);
        aa += (x - ma).powi(2);
        bb += (y - mb).powi(2);
    }
    // A list that never changes still differs from its mean by rounding.
    let moves = |square: f64, mean: f64| square > 1e-20 * n * mean * mean;
    if moves(aa, ma) && moves(bb, mb) { ab / (aa * bb).sqrt() } else { 0.0 }
}

/// Splits the variance of the last list that the first four explain in a straight line: the gain
/// from adding each one, averaged over every order of adding them (Lindeman, Merenda and Gold 1980).
fn shares(seen: &[Vec<f64>; 5]) -> [f64; 4] {
    let r: [[f64; 5]; 4] = std::array::from_fn(|i| std::array::from_fn(|j| if i == j { 1.0 } else { correlation(&seen[i], &seen[j]) }));
    // Variance explained by the drivers whose bits are set.
    let explained = |set: usize| -> f64 {
        let on: Vec<usize> = (0..4).filter(|i| set >> i & 1 == 1).collect();
        let mut a: Vec<Vec<f64>> = on.iter().map(|&i| on.iter().map(|&j| r[i][j]).chain([r[i][4]]).collect()).collect();
        for i in 0..on.len() {
            let pivot = a[i].clone();
            if pivot[i] < 1e-9 {
                continue; // it says nothing the others do not
            }
            for (_, row) in a.iter_mut().enumerate().filter(|(k, _)| *k != i) {
                let f = row[i] / pivot[i];
                row.iter_mut().zip(&pivot).for_each(|(x, p)| *x -= f * p);
            }
        }
        on.iter().zip(&a).enumerate().filter(|(i, (_, row))| row[*i] >= 1e-9).map(|(i, (&d, row))| row[on.len()] / row[i] * r[d][4]).sum()
    };
    // How often a set of each size comes before the driver, over the 24 orders.
    let weight = [6.0, 2.0, 2.0, 6.0];
    std::array::from_fn(|d| (0..16usize).filter(|s| s >> d & 1 == 0).map(|s| weight[s.count_ones() as usize] / 24.0 * (explained(s | 1 << d) - explained(s))).sum::<f64>().clamp(0.0, 1.0))
}

/// The standard normal quantile: Wichura (1988), algorithm AS 241, accurate to about 1 part in 10^16.
pub fn normal(p: f64) -> f64 {
    let ratio = |r: f64, a: [f64; 8], b: [f64; 8]| a.iter().rev().fold(0.0, |s, c| s * r + c) / b.iter().rev().fold(0.0, |s, c| s * r + c);
    let q = p - 0.5;
    if q.abs() <= 0.425 {
        return q
            * ratio(
                0.180625 - q * q,
                [3.3871328727963666080, 1.3314166789178437745e2, 1.9715909503065514427e3, 1.3731693765509461125e4, 4.5921953931549871457e4, 6.7265770927008700853e4, 3.3430575583588128105e4, 2.5090809287301226727e3],
                [1.0, 4.2313330701600911252e1, 6.8718700749205790830e2, 5.3941960214247511077e3, 2.1213794301586595867e4, 3.9307895800092710610e4, 2.8729085735721942674e4, 5.2264952788528545610e3],
            );
    }
    let r = (-(if q < 0.0 { p } else { 1.0 - p }).ln()).sqrt();
    let z = if r <= 5.0 {
        ratio(
            r - 1.6,
            [1.42343711074968357734, 4.63033784615654529590, 5.76949722146069140550, 3.64784832476320460504, 1.27045825245236838258, 2.41780725177450611770e-1, 2.27238449892691845833e-2, 7.74545014278341407640e-4],
            [1.0, 2.05319162663775882187, 1.67638483018380384940, 6.89767334985100004550e-1, 1.48103976427480074590e-1, 1.51986665636164571966e-2, 5.47593808499534494600e-4, 1.05075007164441684324e-9],
        )
    } else {
        ratio(
            r - 5.0,
            [6.65790464350110377720, 5.46378491116411436990, 1.78482653991729133580, 2.96560571828504891230e-1, 2.65321895265761230930e-2, 1.24266094738807843860e-3, 2.71155556874348757815e-5, 2.01033439929228813265e-7],
            [1.0, 5.99832206555887937690e-1, 1.36929880922735805310e-1, 1.48753612908506148525e-2, 7.86869131145613259100e-4, 1.84631831751005468180e-5, 1.42151175831644588870e-7, 2.04426310338993978564e-15],
        )
    };
    if q < 0.0 { -z } else { z }
}

/// One of a stream of random numbers, strictly between 0 and 1, found from its place alone.
fn uniform(seed: u64, trial: usize, k: usize) -> f64 {
    let mix = |mut z: u64| {
        z = z.wrapping_add(0x9e37_79b9_7f4a_7c15);
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    };
    ((mix(mix(mix(seed) ^ trial as u64) ^ k as u64) >> 11) as f64 + 0.5) / (1u64 << 53) as f64
}

impl Work<'_> {
    /// What the simulation adds to one year's growth and margin.
    pub fn shocks(&mut self, p: &str) -> (CellId, CellId) {
        let mut shock = |key, label| self.input(key, Some(p), label, Unit::Percent, "zero in the plan; the simulation draws it", 0.0);
        (shock("GrowthShock", "Added to growth"), shock("MarginShock", "Added to margin"))
    }

    /// The simulation's assumptions. Returns the standard deviations of growth and margin as they were,
    /// and what they were measured from.
    pub fn risk(&mut self, price: CellId) -> ((f64, f64), String) {
        use Unit::*;
        let years = self.recent(10);
        let profit = if self.s.template == tieout_data::Template::Bank { Line::PretaxIncome } else { Line::OperatingIncome };
        // Keep a common contiguous window. A missing year breaks both AR lags and return intervals.
        let mut pairs = Vec::new();
        for &c in years.iter().rev() {
            let (Some(r), Some(p)) = (self.past(Line::Revenue, c), self.past(profit, c)) else { break };
            let year = self.s.column(c).fiscal_year;
            if r <= 0. || !(p / r).is_finite() || pairs.last().is_some_and(|&(y, _, _)| y != year + 1) {
                break;
            }
            pairs.push((year, r, p / r));
        }
        pairs.reverse();
        let growth: Vec<_> = pairs.windows(2).map(|w| w[1].1 / w[0].1 - 1.).collect();
        let margin: Vec<_> = pairs.iter().map(|p| p.2).collect();
        let fit = spread_of(&growth, &margin);
        let r = fit.unwrap_or(Spread { growth: 0.02, margin: 0.02, keep: 0.5, link: 0.0 });
        let from = match fit {
            Some(_) => format!("from the {} years to {}", margin.len(), self.label(self.s.last_annual())),
            None => "a guess; too few years to measure".to_string(),
        };
        let (measured, from) = (from.clone(), format!("default: {from}"));
        let capped = |x: f64, top: f64, what: &str| if x > top { format!("{from}, which give {:.0} points, held at {what} because one-off years should not repeat", 100.0 * x) } else { from.clone() };
        self.input("RiskGrowth", None, "Growth, yearly spread", Percent, &format!("one standard deviation; {}", capped(r.growth, 0.15, "15")), r.growth.min(0.15));
        self.input("RiskMargin", None, "Margin, spread", Percent, &format!("one standard deviation; {}", capped(r.margin, 0.10, "10")), r.margin.min(0.10));
        self.input("RiskKeep", None, "Margin shock left a year later", Percent, &from, r.keep);
        self.input("RiskLink", None, "Growth and margin, correlation", Number, &from, r.link);

        // What is filed is no longer uncertain.
        let (open, note) = match self.s.year_to_date().map(|c| self.s.column(c)) {
            Some(c) => (
                1.0 - ((c.end - c.start).num_days() as f64 / 91.3).round().min(4.0) / 4.0,
                format!("the rest is in the report for {}; industrial shocks apply directly to the remaining sales base", c.label),
            ),
            None => (1.0, "nothing of it is filed yet".to_string()),
        };
        self.input("RiskLeft", None, "First forecast year still open", Percent, &note, open);

        let m = self.market;
        let error = m.beta.as_ref().map(|b| b.value.error);
        let premium = m.equity_premium.as_ref().map_or(0.045, |e| e.value);
        let share = self.equity_share(price);
        // Two estimates of beta that disagree say more about its error than either one alone.
        let gap = m.beta.as_ref().zip(m.industry.as_ref()).map(|(b, i)| {
            let industry = if self.s.template == tieout_data::Template::Bank { i.value.levered_beta } else { i.value.unlevered_beta * (1.0 + 0.75 * (1.0 - share) / share) };
            (industry - b.value.adjusted).abs() / 2.0
        });
        let wide = gap.filter(|g| *g > error.unwrap_or(0.20));
        let note = format!(
            "one standard deviation; default: {} × the equity risk premium{}",
            match (wide, error) {
                (Some(g), _) => format!("half the gap between the industry's beta and the shares' own, {g:.2},"),
                (_, Some(e)) => format!("the error of the beta measured from share prices, {e:.2},"),
                _ => "0.20, a usual error of a five-year beta,".to_string(),
            },
            if share < 1.0 { format!(" × equity's {:.0}% share of capital", 100.0 * share) } else { String::new() }
        );
        self.input("RiskRate", None, "Discount rate, spread", Percent, &note, wide.or(error).unwrap_or(0.20) * premium * share);
        self.input("RiskTerminal", None, "Terminal growth, spread", Percent, "one standard deviation; default: half a point, a judgement", 0.005);
        ((r.growth, r.margin), measured)
    }

    /// Equity's share of capital at market value, before the graph exists.
    fn equity_share(&self, price: CellId) -> f64 {
        use rust_decimal::prelude::ToPrimitive;
        if self.s.template == tieout_data::Template::Bank {
            return 1.0;
        }
        let equity = self.number(price).zip(self.s.shares_outstanding().and_then(|x| x.value.to_f64())).map(|(p, n)| p * n);
        let debt: f64 = [Line::ShortDebt, Line::LongDebt].iter().filter_map(|&l| self.past(l, self.balance)).sum();
        equity.filter(|e| *e > 0.0).map_or(1.0, |e| e / (e + debt))
    }
}

/// Where the shares' value fell in every trial.
#[derive(Clone, Debug)]
pub struct Simulation {
    pub trials: usize,
    /// Trials without a value, such as growth above the discount rate. They are in no other figure.
    pub failed: usize,
    /// Trials in which the owners were left with nothing.
    pub worthless: usize,
    /// Value per share in every other trial, lowest first. Never below zero: owners cannot lose more.
    pub values: Vec<f64>,
    pub mean: f64,
    pub sd: f64,
    /// How much of the variance goes with each driver in a straight line, largest first; what two
    /// drivers explain together is split evenly. Last comes everything else, so that they add up to 1.
    pub drivers: Vec<(&'static str, f64)>,
}

impl Simulation {
    /// The value that a share `q` of the trials fall below.
    pub fn at(&self, q: f64) -> f64 {
        let Some(top) = self.values.len().checked_sub(1) else { return f64::NAN };
        let x = q * top as f64;
        let low = self.values[x as usize];
        low + (x - x.floor()) * (self.values[(x as usize + 1).min(top)] - low)
    }
    /// Share of trials worth more than `x`.
    pub fn above(&self, x: f64) -> f64 {
        if self.values.is_empty() || x.is_nan() {
            return f64::NAN;
        }
        1.0 - self.values.partition_point(|v| *v <= x) as f64 / self.values.len() as f64
    }
    /// Standard error of the mean: how far it could move with another seed.
    pub fn error(&self) -> f64 {
        self.sd / (self.values.len() as f64).sqrt()
    }
}

/// Everything needed to write down one trial's inputs.
struct Draws {
    cells: Vec<CellId>,
    /// Inputs as they stand.
    base: Vec<f64>,
    /// The lowest growth shock of each year that leaves any revenue.
    floor: Vec<f64>,
    seed: u64,
    /// Share of the first year that can still turn out differently.
    open: f64,
    growth: f64,
    margin: f64,
    keep: f64,
    link: f64,
    rate: f64,
    terminal: f64,
}

impl Draws {
    /// Growth shocks, margin shocks, discount rate, terminal growth.
    fn fill(&self, trial: usize, x: &mut [f64]) {
        let n = self.floor.len();
        let z = |k: usize| normal(uniform(self.seed, trial, k));
        let new = (1.0 - self.keep * self.keep).max(0.0).sqrt() * self.margin;
        let own = (1.0 - self.link * self.link).max(0.0).sqrt();
        let mut left = 0.0;
        for i in 0..n {
            let (a, b) = (z(2 * i), z(2 * i + 1));
            let open = if i == 0 { self.open } else { 1.0 };
            x[i] = (self.base[i] + open * self.growth * a).max(self.floor[i]);
            left = self.keep * left + new * (self.link * a + own * b);
            x[n + i] = self.base[n + i] + open * left;
        }
        x[2 * n] = self.base[2 * n] + self.rate * z(2 * n);
        x[2 * n + 1] = self.base[2 * n + 1] + self.terminal * z(2 * n + 1);
    }
}

impl CompanyModel {
    fn draws(&self, s: &State, seed: u64) -> Draws {
        let of = |key: &str| self.model.find(key).expect("every model has it");
        let get = |key: &str| self.model.get(s, of(key));
        let year = |key: &'static str| self.forecast_labels.iter().map(move |p| of(&format!("{key}.{p}")));
        let shift = self.model.get(s, self.keys.growth_shift);
        let cells: Vec<CellId> = year("GrowthShock").chain(year("MarginShock")).chain([self.keys.wacc_shift, self.keys.terminal_growth]).collect();
        Draws {
            base: cells.iter().map(|&c| self.model.get(s, c)).collect(),
            floor: self
                .forecast_labels
                .iter()
                .map(|p| {
                    -0.9 - get(&format!("GrowthRate.{p}")) - shift - self.model.find(&format!("OperatingDrivers.{p}")).map_or(0., |c| self.model.get(s, c))
                })
                .collect(),
            cells,
            seed,
            open: if !self.is_bank() && self.balance.0 != self.last_actual { 1. } else { get("RiskLeft").clamp(0.0, 1.0) },
            growth: get("RiskGrowth"),
            margin: get("RiskMargin"),
            keep: get("RiskKeep").clamp(-1.0, 1.0),
            link: get("RiskLink").clamp(-1.0, 1.0),
            rate: get("RiskRate"),
            terminal: get("RiskTerminal"),
        }
    }

    /// The edits that make up one trial, for running it by hand.
    pub fn scenario(&self, s: &State, seed: u64, trial: usize) -> Vec<(CellId, f64)> {
        let d = self.draws(s, seed);
        let mut x = vec![0.0; d.cells.len()];
        d.fill(trial, &mut x);
        d.cells.into_iter().zip(x).collect()
    }

    /// Any figures of the model in every trial, trial by trial.
    pub fn simulate_cells(&self, s: &State, of: &[CellId], trials: usize, seed: u64) -> Vec<f64> {
        let d = self.draws(s, seed);
        self.model.sweep(&d.cells, of).run(s, trials, |t, x| d.fill(t, x))
    }

    /// Value per share over many random futures. The same seed gives the same futures.
    pub fn simulate(&self, s: &State, trials: usize, seed: u64) -> Simulation {
        let d = self.draws(s, seed);
        let mut values = self.model.sweep(&d.cells, &[self.keys.value]).run(s, trials, |t, x| d.fill(t, x));

        // Which driver moved it: a few thousand trials are plenty to tell.
        let n = d.floor.len();
        let mut x = vec![0.0; d.cells.len()];
        let mut seen: [Vec<f64>; 5] = Default::default();
        for (t, &v) in values.iter().enumerate().take(20_000).filter(|(_, v)| !v.is_nan()) {
            d.fill(t, &mut x);
            for (list, y) in seen.iter_mut().zip([x[..n].iter().sum(), x[2 * n - 1], x[2 * n], x[2 * n + 1], v.max(0.0)]) {
                list.push(y);
            }
        }
        let mut drivers: Vec<(&'static str, f64)> = ["Growth", "Margin", "Discount rate", "Terminal growth"].into_iter().zip(shares(&seen)).collect();
        drivers.sort_by(|a, b| b.1.total_cmp(&a.1));
        let named: f64 = drivers.iter().map(|d| d.1).sum();
        drivers.push(("Everything else", if named > 0.0 { (1.0 - named).max(0.0) } else { 0.0 }));

        values.retain(|v| v.is_finite());
        let mut worthless = 0;
        for v in &mut values {
            worthless += usize::from(*v <= 0.0);
            *v = v.max(0.0);
        }
        values.sort_unstable_by(f64::total_cmp);
        let (mut mean, mut square) = (0.0, 0.0);
        for (i, v) in values.iter().enumerate() {
            let step = v - mean;
            mean += step / (i + 1) as f64;
            square += step * (v - mean);
        }
        let count = values.len();
        if count == 0 {
            (mean, square) = (f64::NAN, f64::NAN);
        }
        Simulation { trials, failed: trials - count, worthless, sd: (square / count.max(2).saturating_sub(1) as f64).sqrt(), mean, values, drivers }
    }
}
