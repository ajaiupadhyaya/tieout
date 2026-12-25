//! What each method says the shares are worth, side by side.

use tieout_engine::{CellId, State};

use crate::company::CompanyModel;
use crate::layout::SheetId;

/// One method's low, middle and high value per share.
#[derive(Clone, Debug)]
pub struct Range {
    pub label: String,
    /// What low and high stand for.
    pub note: String,
    pub low: f64,
    pub mid: f64,
    pub high: f64,
    /// The figure to trace.
    pub cell: Option<CellId>,
    /// A record of prices, not an estimate of value.
    pub history: bool,
}

/// Method, cells for low, middle and high, and what the ends stand for. Empty keys are
/// ends that need the model run again.
pub(crate) const METHODS: [(&str, [&str; 3], &str); 8] = [
    ("Discounted cash flow", ["", "ValuePerShare", ""], "half a point either way on the discount rate and terminal growth"),
    ("The same, sold at a multiple", ["", "ExitValue", ""], "one turn of EBITDA either way at the end"),
    ("EV ÷ EBITDA of peers, LTM", ["CompsLow.EvEbitda", "CompsMid.EvEbitda", "CompsHigh.EvEbitda"], "25th to 75th percentile of the peers"),
    ("EV ÷ EBITDA of peers, year ahead", ["CompsLow.EvEbitdaAhead", "CompsMid.EvEbitdaAhead", "CompsHigh.EvEbitdaAhead"], "25th to 75th percentile of the peers"),
    ("Price ÷ earnings of peers, LTM", ["CompsLow.Pe", "CompsMid.Pe", "CompsHigh.Pe"], "25th to 75th percentile of the peers"),
    ("Price ÷ earnings of peers, year ahead", ["CompsLow.PeAhead", "CompsMid.PeAhead", "CompsHigh.PeAhead"], "25th to 75th percentile of the peers"),
    ("Buyout, highest price", ["MaxPriceLow", "MaxPrice", "MaxPriceHigh"], "five points more or less than the return a sponsor wants"),
    ("Past year of closing prices", ["YearLow", "", "YearHigh"], "lowest and highest, adjusted for splits"),
];

impl CompanyModel {
    /// The multiples of the peers that a method rests on, usable or not.
    pub(crate) fn peers_behind(&self, middle: &str) -> Option<Vec<CellId>> {
        let key = format!("Peer{}", middle.strip_prefix("CompsMid.")?);
        Some(self.model.ids().filter(|&c| self.model.cell(c).key.split('.').next() == Some(&key)).collect())
    }

    pub fn ranges(&self, s: &State) -> Vec<Range> {
        let Some(sheet) = self.sheets.iter().find(|s| s.id == SheetId::Range) else { return vec![] };
        let get = |c: Option<CellId>| c.map_or(f64::NAN, |c| self.model.get(s, c));
        sheet
            .rows
            .iter()
            .filter(|r| r.cells.len() == 3)
            .map(|r| {
                let method = METHODS.iter().find(|m| m.0 == r.label).expect("rows are made from the methods");
                let mut x = [0, 1, 2].map(|i| get(r.cells[i]));
                match method.1[1] {
                    "ValuePerShare" => {
                        let g = self.grid(s, &[-0.005, 0.005], &[-0.005, 0.005]);
                        (x[0], x[2]) = (g[1][0], g[0][1]);
                    }
                    "ExitValue" => {
                        // Without profit in the last twelve months the multiple itself is typed.
                        if let (Some(shift), Some(value)) = (self.model.find("ExitShift").or(self.model.find("ExitMultiple")), r.cells[1]) {
                            let mut t = s.clone();
                            for (i, by) in [(0, -1.0), (2, 1.0)] {
                                self.model.set(&mut t, &[(shift, self.model.get(s, shift) + by)]);
                                x[i] = self.model.get(&t, value);
                            }
                        }
                    }
                    _ => {}
                }
                // On a loss a higher multiple means a lower value.
                if x[0] > x[2] {
                    x.swap(0, 2);
                }
                let note = match self.peers_behind(method.1[1]) {
                    Some(cells) => format!("{}: {} of {}", method.2, cells.iter().filter(|&&c| !self.model.get(s, c).is_nan()).count(), cells.len()),
                    None => method.2.to_string(),
                };
                Range { label: r.label.clone(), note, low: x[0], mid: x[1], high: x[2], cell: r.cells[1].or(r.cells[0]), history: method.1[1].is_empty() }
            })
            .collect()
    }
}
