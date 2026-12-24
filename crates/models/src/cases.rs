//! The cases a company opens with, and what they are compared by.

use std::collections::HashMap;

use tieout_engine::{CellId, State};

use crate::company::CompanyModel;
use crate::credit::RECOVERY;

/// One way things could go: the whole model with some assumptions of its own.
#[derive(Clone)]
pub struct Case {
    pub name: String,
    /// Where its assumptions come from.
    pub about: String,
    pub state: State,
    /// Figures this case sets for itself. All others follow the base case.
    pub own: HashMap<CellId, f64>,
}

impl CompanyModel {
    /// The plan as it stands in `s`, and three cases around it. Upside and downside move growth
    /// and margin by one standard deviation of the company's own history, at most ten and five
    /// points. Stress puts the downturn of the credit screen on top of the downside.
    pub fn cases(&self, s: &State) -> Vec<Case> {
        let (growth, margin) = (self.keys.growth_shift, self.keys.margin_shift);
        let (g, m) = (self.volatility.0.min(0.10), self.volatility.1.min(0.05));
        let case = |name: &str, about: String, own: Vec<(CellId, f64)>| {
            let mut state = s.clone();
            self.model.set(&mut state, &own);
            Case { name: name.into(), about, state, own: own.into_iter().collect() }
        };
        let shift = |sign: f64| vec![(growth, self.model.get(s, growth) + sign * g), (margin, self.model.get(s, margin) + sign * m)];
        let held = if self.volatility.0 > 0.10 || self.volatility.1 > 0.05 { ", held at ten and five points" } else { "" };
        let points = |sign: &str| {
            format!("Growth {sign}{:.1} and margin {sign}{:.1} points every year: one standard deviation, {}{held}", 100.0 * g, 100.0 * m, self.measured)
        };
        let up = case("Upside", points("+"), shift(1.0));
        let down = case("Downside", points("-"), shift(-1.0));
        let d = &self.downturn;
        let about = format!(
            "Downside, and a downturn in {} that fades over three years. Revenue {:.0}% lower: {}. Margin {:.1} points lower: {}",
            self.forecast_labels[d.begins], 100.0 * d.fall.0, d.fall.1, 100.0 * d.squeeze.0, d.squeeze.1
        );
        let hard = shift(-1.0).into_iter().chain(self.shocks_of_downturn(&down.state)).collect();
        vec![case("Base", "The plan as it stands".into(), vec![]), up, down, case("Stress", about, hard)]
    }

    /// The downturn as changes to each year's growth and margin, on top of the plan in `s`.
    fn shocks_of_downturn(&self, s: &State) -> Vec<(CellId, f64)> {
        let d = &self.downturn;
        let of = |key: &str, year: &str| self.model.find(&format!("{key}.{year}")).expect("every forecast year has it");
        let hit = |i: usize| if i < d.begins { 0.0 } else { (1.0 - (i - d.begins) as f64 / RECOVERY).max(0.0) };
        let mut out = vec![];
        let mut before = 1.0;
        for (i, y) in self.forecast_labels.iter().enumerate() {
            let level = 1.0 - d.fall.0 * hit(i);
            if level != before {
                let shock = of("GrowthShock", y);
                let now = self.model.get(s, shock);
                let rate = self.model.get(s, of("GrowthRate", y));
                let changes = self.model.get(s, self.keys.growth_shift) + now;
                let grows = 1.0 + rate + changes;
                out.push((shock, now + grows * (level / before - 1.0)));
                // The part of a first year that is reported stays, so the year falls by less, and
                // the next one starts from there.
                before = if i == 0 { 1.0 - self.still_open(s, y, rate, changes) * (1.0 - level) } else { level };
            }
            if hit(i) > 0.0 {
                let shock = of("MarginShock", y);
                out.push((shock, self.model.get(s, shock) - d.squeeze.0 * hit(i)));
            }
        }
        out
    }

    /// How far a year falls for each part its growth is cut by: all the way, unless some of it is reported.
    fn still_open(&self, s: &State, y: &str, rate: f64, changes: f64) -> f64 {
        let get = |key: &str| self.model.find(key).map(|c| self.model.get(s, c));
        let grows = 1.0 + rate + changes;
        match (&self.rest, get(&format!("StillOpen.{y}"))) {
            // Assets grow from the latest report at a yearly rate for the part of the year left.
            (Some(_), _) if self.is_bank() => get(&format!("YearPart.{y}")).map_or(1.0, |x| x * grows / (1.0 + x * (rate + changes))),
            (Some(r), _) => get(&format!("Revenue.{}", r.left)).zip(get(&format!("Revenue.{y}"))).map_or(1.0, |(a, b)| a / b),
            (None, Some(x)) => x * grows / (1.0 + rate + x * changes),
            (None, None) => 1.0,
        }
    }

    /// What cases are compared by: value, the last forecast year, earnings and leverage in the
    /// year a downturn would come, and what the deals return.
    pub fn compared(&self) -> Vec<CellId> {
        let last = self.forecast_labels.last().map_or("", String::as_str);
        let years = |key: &str| -> Vec<CellId> { self.model.ids().filter(|&c| self.model.cell(c).key.strip_prefix(key).is_some_and(|k| k.starts_with('.'))).collect() };
        let find = |key: &str| self.model.find(key);
        let then = |key: &str| self.model.find(&format!("{key}.{last}"));
        // By the last year a downturn has faded, so the year it comes is shown as well.
        let hit = &self.forecast_labels[self.downturn.begins];
        let soon = |key: &str| self.model.find(&format!("{key}.{hit}")).filter(|_| hit != last);
        let mut out = vec![Some(self.keys.value), Some(self.keys.upside), find("ExitValue")];
        if self.is_bank() {
            out.extend([find("EquityValue"), find("EquityRate"), then("Revenue"), then("CommonIncome"), soon("EarningsPerShare"), then("EarningsPerShare"), then("ReturnOnEquity"), soon("TangibleRatio"), then("TangibleRatio")]);
        } else {
            out.extend([find("EnterpriseValue"), find("Wacc"), then("Revenue"), then("OperatingMargin"), then("FreeCashFlow"), soon("EarningsPerShare"), then("EarningsPerShare"), soon("Leverage"), then("Leverage")]);
            out.extend([find("SponsorIrr"), find("SponsorMultiple"), years("DebtLeverage").last().copied()]);
            let change = years("Accretion");
            out.push(change.first().copied());
            out.extend(change[1.min(change.len())..].last().map(|&c| Some(c)));
        }
        out.into_iter().flatten().collect()
    }
}
