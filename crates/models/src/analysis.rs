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
        self.across(s, (self.keys.wacc_shift, rates), (self.keys.terminal_growth, growths), &[self.keys.value]).remove(0)
    }

    /// Some figures for each pair of changes to two assumptions: by figure, then by row, then by column.
    pub fn across(&self, s: &State, (down, rows): (CellId, &[f64]), (over, cols): (CellId, &[f64]), of: &[CellId]) -> Vec<Vec<Vec<f64>>> {
        let mut t = s.clone();
        let (a, b) = (self.model.get(s, down), self.model.get(s, over));
        let mut out = vec![vec![vec![f64::NAN; cols.len()]; rows.len()]; of.len()];
        for (i, x) in rows.iter().enumerate() {
            for (j, y) in cols.iter().enumerate() {
                self.model.set(&mut t, &[(down, a + x), (over, b + y)]);
                for (k, &c) in of.iter().enumerate() {
                    out[k][i][j] = self.model.get(&t, c);
                }
            }
        }
        out
    }

    /// The yearly growth, or margin, change that would make the shares worth today's price.
    pub fn implied(&self, s: &State) -> Implied {
        let price = self.model.get(s, self.keys.price);
        let seek = |c, lo, hi| {
            let root = self.model.goal_seek(s, c, self.keys.value, price, lo, hi).ok()?;
            let mut test = s.clone();
            self.model.set(&mut test, &[(c, root)]);
            let feasible =
                self.forecast_labels.iter().all(|p| self.model.find(&format!("OperatingViolation.{p}")).is_none_or(|id| self.model.get(&test, id) == 0.));
            (feasible && self.model.loop_errors(&test).is_empty() && (self.model.get(&test, self.keys.value) - price).abs() < 1e-6 * price.abs().max(1.))
                .then_some(root)
        };
        Implied { growth: seek(self.keys.growth_shift, -0.4, 0.6), margin: seek(self.keys.margin_shift, -0.6, 0.8) }
    }
}
