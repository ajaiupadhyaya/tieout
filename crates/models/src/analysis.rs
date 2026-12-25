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
    pub growth: Answer,
    pub margin: Answer,
}

/// What a search for an assumption came to.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Answer {
    At(f64),
    /// Only this gets there, and then some month would have no sales or no running costs.
    Outside(f64),
    /// Nothing in a wide range gets there.
    #[default]
    None,
}

impl Answer {
    /// The answer, if a business could really do it.
    pub fn possible(self) -> Option<f64> {
        if let Answer::At(x) = self { Some(x) } else { None }
    }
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
            let Ok(x) = self.model.goal_seek(s, c, self.keys.value, price, lo, hi) else { return Answer::None };
            let mut t = s.clone();
            self.model.set(&mut t, &[(c, x)]);
            if self.could_operate(&t) { Answer::At(x) } else { Answer::Outside(x) }
        };
        Implied { growth: seek(self.keys.growth_shift, -0.4, 0.6), margin: seek(self.keys.margin_shift, -0.6, 0.8) }
    }
}
