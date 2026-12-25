//! Tables across two assumptions. The app draws them and the workbook has Excel fill them;
//! both take the list from here.

use tieout_engine::{CellId, State};

use crate::company::CompanyModel;
use crate::layout::SheetId;

/// An assumption, and how far to step away from where it stands. The middle step is none.
#[derive(Clone)]
pub struct Axis {
    pub lever: CellId,
    pub steps: [f64; 5],
}

/// What the rows of a table are.
#[derive(Clone)]
pub enum Down {
    Lever(Axis),
    /// A year for each row, and the figure for that year.
    Years(Vec<(String, CellId)>),
    /// Several figures of the model, each with a short name.
    Lines(Vec<(String, CellId)>),
}

#[derive(Clone)]
pub struct Grid {
    /// The screen it belongs to.
    pub sheet: SheetId,
    pub title: String,
    /// The figure shown. The middle of the table is this figure as it stands; otherwise the last row's middle is.
    pub result: CellId,
    pub down: Down,
    pub over: Axis,
}

fn by(step: f64) -> [f64; 5] {
    [-2.0, -1.0, 0.0, 1.0, 2.0].map(|k| k * step)
}

/// 1, 2 or 5 and noughts, at most `x`.
fn round_down(x: f64) -> f64 {
    let unit = 10f64.powf(x.log10().floor());
    [5.0, 2.0, 1.0].into_iter().map(|k| k * unit).find(|y| *y <= x).unwrap_or(unit)
}

impl Grid {
    /// The figure a row shows.
    pub fn shows(&self, row: usize) -> CellId {
        match &self.down {
            Down::Lever(_) => self.result,
            Down::Years(y) | Down::Lines(y) => y[row].1,
        }
    }

    /// Whether a cell is marked as the figure as it stands.
    pub fn stands(&self, row: usize, col: usize) -> bool {
        col == 2 && match &self.down {
            Down::Lever(_) => row == 2,
            Down::Years(y) => row + 1 == y.len(),
            Down::Lines(_) => true,
        }
    }
}

impl CompanyModel {
    /// The assumption that moves the multiple a sale is made at.
    pub(crate) fn exit_lever(&self) -> Option<CellId> {
        let find = |k: &str| self.model.find(k);
        find("ExitValue").and(find("ExitShift").or(find("ExitMultiple")))
    }

    /// Every table, in the order of the screens. Those of one screen come in pairs that belong side by side.
    pub fn grids(&self) -> Vec<Grid> {
        let find = |k: &str| self.model.find(k);
        let mut out = vec![];
        let rate = Axis { lever: self.keys.wacc_shift, steps: by(0.005) };
        let growth = Axis { lever: self.keys.terminal_growth, steps: by(0.005) };
        out.push(Grid { sheet: SheetId::Value, title: "Value per share: discount rate × terminal growth".into(), result: self.keys.value, down: Down::Lever(rate.clone()), over: growth });
        let Some(exit) = self.exit_lever() else { return out };
        let exit = Axis { lever: exit, steps: by(if self.is_bank() { 0.1 } else { 1.0 }) };
        if let Some(value) = find("ExitValue") {
            let title = "Value per share if sold at a multiple: discount rate × exit multiple".into();
            out.push(Grid { sheet: SheetId::Value, title, result: value, down: Down::Lever(rate), over: exit.clone() });
        }
        if let (Some(irr), Some(times), Some(premium), Some(loan)) = (find("SponsorIrr"), find("SponsorMultiple"), find("OfferPremium"), find("TermTurns")) {
            let mut pair = |what: &str, down: &dyn Fn(&str) -> Down| {
                for (name, key, result) in [("Yearly return", "Irr", irr), ("Money multiple", "Moic", times)] {
                    out.push(Grid { sheet: SheetId::Buyout, title: format!("{name}: {what} × exit multiple"), result, down: down(key), over: exit.clone() });
                }
            };
            pair("premium", &|_| Down::Lever(Axis { lever: premium, steps: by(0.05) }));
            pair("term loan", &|_| Down::Lever(Axis { lever: loan, steps: by(0.5) }));
            pair("year of sale", &|key| Down::Years(self.by_year(key)));
        }
        if let (Some(premium), Some(stock), Some(savings)) = (find("DealPremium"), find("StockShare"), find("Synergies")) {
            let years = self.by_year("Accretion");
            let mut ends = vec![years.first(), years.last()];
            ends.dedup_by_key(|y| y.map(|y| y.1));
            // What every price would mean, line by line.
            let wide = Axis { lever: premium, steps: by(0.1) };
            let mut lines = |title: String, of: &[(&str, Option<CellId>)]| {
                let rows: Vec<(String, CellId)> = of.iter().filter_map(|(name, c)| c.map(|c| (name.to_string(), c))).collect();
                let Some(last) = rows.last() else { return };
                out.push(Grid { sheet: SheetId::Merger, title, result: last.1, down: Down::Lines(rows), over: wide.clone() });
            };
            let target = self.bought.as_deref().unwrap_or_default();
            lines(format!("What {target} costs: each figure × premium"), &[("A share", find("DealPrice")), ("Shares", find("DealEquity")), ("With debt", find("DealEnterprise")), ("÷ EBITDA", find("DealMultiple")), ("÷ profit", find("DealPe"))]);
            lines(format!("What {}'s holders give: each figure × premium", self.ticker), &[("Shares", find("NewShares")), ("Ratio", find("ExchangeRatio")), ("Given up", find("TargetHolders")), ("Leverage", find("DealLeverage")), ("EPS", years.first().map(|y| y.1))]);
            let premium = Axis { lever: premium, steps: by(0.05) };
            for (what, over) in [("paid in stock", Axis { lever: stock, steps: by(0.25) }), ("yearly savings", Axis { lever: savings, steps: by(self.savings_step()) })] {
                for (year, result) in ends.iter().flatten() {
                    let title = format!("Change in earnings per share, {year}: premium × {what}");
                    out.push(Grid { sheet: SheetId::Merger, title, result: *result, down: Down::Lever(premium.clone()), over: over.clone() });
                }
            }
        }
        out
    }

    /// The figure a lever is judged by: a multiple itself rather than the change in it.
    pub fn level(&self, lever: CellId) -> CellId {
        if Some(lever) == self.exit_lever() { self.model.find("ExitMultiple").unwrap_or(lever) } else { lever }
    }

    /// A line's figures by year, in order.
    fn by_year(&self, key: &str) -> Vec<(String, CellId)> {
        self.model
            .ids()
            .filter_map(|c| {
                let (k, year) = self.model.cell(c).key.split_once('.')?;
                (k == key).then(|| (year.to_string(), c))
            })
            .collect()
    }

    /// A round amount near one percent of what the target sells in a year.
    fn savings_step(&self) -> f64 {
        let get = |c: Option<CellId>| c.map_or(f64::NAN, |c| self.model.get(&self.start, c));
        let first = self.by_year("Accretion").first().map_or(String::new(), |y| y.0.clone());
        let (ours, part) = (get(self.model.find(&format!("Revenue.{first}"))), get(self.model.find("ContributionRevenue")));
        let one = 0.01 * (ours / part - ours);
        if one > 0.0 { round_down(one) } else { 1e7 }
    }

    /// The figures of a table, row by row, each from a full run of the model.
    pub fn table(&self, s: &State, g: &Grid) -> Vec<Vec<f64>> {
        let over = (g.over.lever, &g.over.steps[..]);
        match &g.down {
            Down::Lever(a) => self.across(s, (a.lever, &a.steps), over, &[g.result]).remove(0),
            Down::Years(y) | Down::Lines(y) => {
                let of: Vec<CellId> = y.iter().map(|y| y.1).collect();
                // The rows are figures of one run, so nothing moves from row to row.
                self.across(s, (g.over.lever, &[0.0]), over, &of).into_iter().map(|mut rows| rows.remove(0)).collect()
            }
        }
    }
}
