use tieout_engine::{CellId, State};

use crate::company::CompanyModel;

/// Value per share with one assumption moved down and up by a step.
#[derive(Clone, Debug)]
pub struct Bar {
    pub cell: CellId,
    pub label: String,
    pub step: f64,
    pub down: f64,
    pub up: f64,
}

impl Bar {
    pub fn spread(&self) -> f64 {
        let s = (self.up - self.down).abs();
        if s.is_nan() { f64::INFINITY } else { s }
    }
}

/// What today's price asks of the forecast, one assumption at a time.
#[derive(Clone, Copy, Debug, Default)]
pub struct Implied {
    pub growth: Option<f64>,
    pub margin: Option<f64>,
}

impl CompanyModel {
    fn value_with(&self, t: &mut State, s: &State, edits: &[(CellId, f64)]) -> f64 {
        self.model.set(t, edits);
        let v = self.model.get(t, self.keys.value);
        let back: Vec<_> = edits.iter().map(|&(c, _)| (c, self.model.get(s, c))).collect();
        self.model.set(t, &back);
        v
    }

    /// The assumptions that matter most, by full recalculation, largest first.
    pub fn sensitivities(&self, s: &State) -> Vec<Bar> {
        let k = &self.keys;
        let find = |key: &str| self.model.find(key);
        let mut t = s.clone();
        let candidates = [
            (Some(k.wacc_shift), "Discount rate"),
            (Some(k.growth_shift), "Growth, every year"),
            (Some(k.margin_shift), "Margin, every year"),
            (Some(k.terminal_growth), "Terminal growth"),
            (Some(k.ronic), "Reinvestment return"),
            (find("TerminalTax"), "Tax after forecast"),
            (find("EquityPremium"), "Equity risk premium"),
        ];
        let step = 0.01;
        let mut bars: Vec<Bar> = candidates
            .into_iter()
            .filter_map(|(c, label)| {
                let c = c?;
                let now = self.model.get(s, c);
                Some(Bar {
                    cell: c,
                    label: label.into(),
                    step,
                    down: self.value_with(&mut t, s, &[(c, now - step)]),
                    up: self.value_with(&mut t, s, &[(c, now + step)]),
                })
            })
            .collect();
        bars.sort_by(|a, b| b.spread().total_cmp(&a.spread()));
        bars
    }

    /// Value per share for each pair of changes to the discount rate (rows) and to
    /// terminal growth (columns).
    pub fn grid(&self, s: &State, rates: &[f64], growths: &[f64]) -> Vec<Vec<f64>> {
        let mut t = s.clone();
        let at = |c| self.model.get(s, c);
        let (r, g) = (at(self.keys.wacc_shift), at(self.keys.terminal_growth));
        rates
            .iter()
            .map(|dr| {
                growths
                    .iter()
                    .map(|dg| self.value_with(&mut t, s, &[(self.keys.wacc_shift, r + dr), (self.keys.terminal_growth, g + dg)]))
                    .collect()
            })
            .collect()
    }

    /// The yearly growth, or margin, change that would make the shares worth today's price.
    pub fn implied(&self, s: &State) -> Implied {
        let price = self.model.get(s, self.keys.price);
        let seek = |c, lo, hi| self.model.goal_seek(s, c, self.keys.value, price, lo, hi).ok();
        Implied { growth: seek(self.keys.growth_shift, -0.4, 0.6), margin: seek(self.keys.margin_shift, -0.6, 0.8) }
    }

    /// Upside and downside: growth and margin moved by one standard deviation of the
    /// company's own history, at most ten and five points.
    pub fn default_cases(&self, s: &State) -> (Vec<(CellId, f64)>, Vec<(CellId, f64)>) {
        let (g, m) = (self.volatility.0.min(0.10), self.volatility.1.min(0.05));
        let shift = |sign: f64| {
            [(self.keys.growth_shift, g), (self.keys.margin_shift, m)]
                .map(|(c, d)| (c, self.model.get(s, c) + sign * d))
                .to_vec()
        };
        (shift(1.0), shift(-1.0))
    }
}
