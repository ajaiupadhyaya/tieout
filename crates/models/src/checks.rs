//! What the model can say about itself, in three parts that are easy to take for one another:
//! whether its own arithmetic holds, what the filings can prove, and whether the plan could happen.
//!
//! A stress case can be worked out correctly and still break a covenant. The first part would
//! pass and the last would ask a question. The app, its printed output and the workbook all
//! read the checks from here.

use tieout_data::{Statements, TieStatus};
use tieout_engine::{CellId, Kind, State, Unit};

use crate::company::{CompanyModel, Work};
use crate::comps::METRICS;
use crate::layout::SheetId;
use crate::limits::limits;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Area {
    /// Does the model agree with itself?
    Arithmetic,
    /// What do independent figures in the filings, and other companies, back up?
    Filings,
    /// Could it happen?
    Plausible,
}

impl Area {
    pub const ALL: [Area; 3] = [Area::Arithmetic, Area::Filings, Area::Plausible];
    pub fn title(self) -> &'static str {
        match self {
            Area::Arithmetic => "Does the model add up?",
            Area::Filings => "What do the filings prove?",
            Area::Plausible => "Could it happen?",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    Pass,
    Look,
    /// There is nothing to test it against. That is not a pass.
    Untested,
}

/// How to tell. Cells are in the units of the model.
#[derive(Clone, Debug)]
pub enum Test {
    /// It has a value at all.
    Number(CellId),
    /// Every cell is `target`, give or take `room`.
    Near { cells: Vec<CellId>, target: f64, room: f64 },
    /// Every cell is at least `floor`.
    AtLeast { cells: Vec<CellId>, floor: f64 },
    /// Every cell is within `room` of the range of `record`.
    Like { cells: Vec<CellId>, record: Vec<CellId>, room: f64 },
    /// The first is no more than the second.
    NoMore(CellId, CellId),
    Same { a: CellId, b: CellId, room: f64 },
    /// Every assumption is within its limits.
    Limits,
    /// Enough of them have a value: how many are needed.
    Enough { cells: Vec<CellId>, names: Vec<String> },
    /// Settled when the filings were read.
    Told(Outcome, String),
}

#[derive(Clone, Debug)]
pub struct Check {
    pub area: Area,
    pub label: String,
    pub test: Test,
}

/// What a check found.
#[derive(Clone, Debug)]
pub struct Found {
    pub outcome: Outcome,
    /// Where it first goes wrong: a year, or the name of an assumption.
    pub first: Option<String>,
    /// The figure furthest out, or not a number where there is none.
    pub worst: f64,
    /// More about it, for a reader.
    pub words: String,
}

pub(crate) const LIMITS: &str = "Every assumption is within the limits set for it";
/// Filed balance sheets are rounded to the million, line by line. In dollars.
const ROUNDING: f64 = 5e6;

/// What the filings say about themselves, settled while they are at hand.
pub(crate) fn proofs(w: &Work) -> Vec<Check> {
    let s: &Statements = w.s;
    let mut out = vec![];
    let annual = s.last_annual();
    for (c, all) in [(annual, true), (w.balance, false)] {
        if !all && c == annual {
            continue;
        }
        for t in s.ties(c).into_iter().filter(|t| all || t.kind == tieout_data::TieKind::BalanceSheet) {
            let (outcome, words) = match t.status {
                TieStatus::Tied => (Outcome::Pass, String::new()),
                TieStatus::Broken => (Outcome::Look, "the filed figures do not agree".to_string()),
                TieStatus::Untestable(why) => (Outcome::Untested, why.to_string()),
            };
            out.push(Check { area: Area::Filings, label: format!("{}, {}", t.kind.label(), s.column(c).label), test: Test::Told(outcome, words) });
        }
    }
    out
}

impl CompanyModel {
    /// Cells with this key for every year, company or method there is one for, in order.
    fn every(&self, key: &str) -> Vec<CellId> {
        self.model.ids().filter(|&c| self.model.cell(c).key.split('.').next() == Some(key)).collect()
    }

    /// Those of a line that are forecast, the months left of this year among them.
    fn ahead(&self, key: &str) -> Vec<CellId> {
        let left = self.rest.as_ref().map(|r| r.left.clone());
        left.iter().chain(&self.forecast_labels).filter_map(|p| self.model.find(&format!("{key}.{p}"))).collect()
    }

    pub fn checks(&self) -> Vec<Check> {
        let find = |k: &str| self.model.find(k);
        let mut out = vec![];
        let mut add = |area, label: &str, test| out.push(Check { area, label: label.into(), test });

        add(Area::Arithmetic, "The value per share is a number", Test::Number(self.keys.value));
        for (label, key, room) in [
            ("The forecast balance sheet balances every year", "BalanceCheck", ROUNDING),
            ("The buyout balance sheet balances every year", "BuyoutCheck", ROUNDING),
            ("The combined balance sheet balances", "PfCheck", ROUNDING),
            ("Excess returns and distributions give one value", "ValueCheck", 1e-3),
        ] {
            let cells = self.every(key);
            if !cells.is_empty() {
                add(Area::Arithmetic, label, Test::Near { cells, target: 0.0, room });
            }
        }
        for (label, a, b) in [("Buyout sources equal uses", "UsesTotal", "SourcesTotal"), ("Merger sources equal uses", "DealUses", "DealSources")] {
            if let (Some(a), Some(b)) = (find(a), find(b)) {
                add(Area::Arithmetic, label, Test::Same { a, b, room: 1e3 });
            }
        }

        out.extend(self.proofs.iter().cloned());
        let mut add = |area, label: &str, test| out.push(Check { area, label: label.into(), test });
        let peers = self.every("PeerEvEbitda");
        if !peers.is_empty() {
            let ahead = self.sheets.iter().find(|s| s.id == SheetId::Peers).and_then(|s| s.columns.last()?.rsplit(", ").next().map(String::from)).unwrap_or_default();
            for (suffix, year) in [("", "LTM"), ("Ahead", ahead.as_str())] {
                for m in &METRICS {
                    let cells = self.every(&format!("Peer{}{suffix}", m.key));
                    let names = cells.iter().map(|&c| self.model.cell(c).period.clone().unwrap_or_default()).collect();
                    add(Area::Filings, &format!("Companies with {}, {year}", m.name), Test::Enough { cells, names });
                }
            }
        }

        add(Area::Plausible, LIMITS, Test::Limits);
        let sales = self.ahead("Revenue");
        add(Area::Plausible, "Sales stay above nothing", Test::AtLeast { cells: sales, floor: 0.0 });
        let costs = self.ahead("OtherCosts");
        if !costs.is_empty() {
            add(Area::Plausible, "Running costs stay above nothing", Test::AtLeast { cells: costs, floor: 0.0 });
        }
        let actual = |key: &str| -> Vec<CellId> {
            let now = self.sheets.iter().find(|s| s.id == SheetId::Filings).map_or(&[][..], |s| &s.columns);
            now.iter().filter(|c| c.starts_with("FY")).filter_map(|p| find(&format!("{key}.{p}"))).collect()
        };
        let mut margins = self.ahead("OperatingMargin");
        margins.extend(self.rest.as_ref().and_then(|r| find(&format!("PartMargin.{}", r.left))));
        let record: Vec<CellId> = actual("OperatingMargin").into_iter().filter(|&c| !self.model.get(&self.start, c).is_nan()).collect();
        if !margins.is_empty() && record.len() > 1 {
            add(Area::Plausible, "Operating margins are near what its years have shown", Test::Like { cells: margins, record, room: 0.05 });
        }
        if let Some(rate) = find("RiskFree") {
            add(Area::Plausible, "It grows no faster for ever than the risk-free rate", Test::NoMore(self.keys.terminal_growth, rate));
        }
        for (label, key) in [("The buyout keeps to its leverage covenant", "LeverageRoom"), ("The buyout keeps to its interest covenant", "CoverageRoom")] {
            let cells = self.every(key);
            if !cells.is_empty() {
                add(Area::Plausible, label, Test::AtLeast { cells, floor: 0.0 });
            }
        }
        let gap = self.every("FundingGap");
        if !gap.is_empty() {
            add(Area::Plausible, "The buyout never needs more than its revolver", Test::Near { cells: gap, target: 0.0, room: 1e3 });
        }
        if let Some(c) = find("IntegrationTotal") {
            add(Area::Plausible, "The cost of integrating is spread over the years in full", Test::Near { cells: vec![c], target: 1.0, room: 1e-6 });
        }
        out
    }

    /// Assumptions outside their limits, and those that are missing.
    pub fn out_of_limits(&self, s: &State) -> Vec<CellId> {
        let inputs = self.model.ids().filter(|&c| self.model.cell(c).kind == Kind::Input);
        inputs
            .filter(|&c| {
                let (x, (lo, hi)) = (self.model.get(s, c), limits(self.model.cell(c)));
                x < lo || x > hi
            })
            .collect()
    }

    pub fn look_at(&self, s: &State, check: &Check) -> Found {
        let get = |c: &CellId| self.model.get(s, *c);
        let year = |c: &CellId| self.model.cell(*c).period.clone();
        // The first that fails, the one furthest out, and whether any is missing.
        let judge = |cells: &[CellId], out: &dyn Fn(f64) -> f64| {
            let first = cells.iter().find(|c| !(out(get(c)) <= 0.0));
            let worst = cells.iter().copied().max_by(|a, b| out(get(a)).total_cmp(&out(get(b))));
            // What could not be worked out when the model opened is not something that went wrong.
            let blank = cells.iter().any(|&c| get(&c).is_nan() && self.model.get(&self.start, c).is_nan());
            Found {
                outcome: if blank { Outcome::Untested } else if first.is_some() { Outcome::Look } else { Outcome::Pass },
                first: first.and_then(year),
                worst: worst.map_or(f64::NAN, |c| get(&c)),
                words: String::new(),
            }
        };
        let plain = |ok: bool| Found { outcome: if ok { Outcome::Pass } else { Outcome::Look }, first: None, worst: f64::NAN, words: String::new() };
        match &check.test {
            Test::Number(c) => plain(!get(c).is_nan()),
            Test::Near { cells, target, room } => judge(cells, &|x| (x - target).abs() - room),
            Test::AtLeast { cells, floor } => judge(cells, &|x| floor - x),
            Test::Like { cells, record, room } => {
                let past: Vec<f64> = record.iter().map(get).collect();
                let (lo, hi) = (past.iter().copied().fold(f64::INFINITY, f64::min), past.iter().copied().fold(f64::NEG_INFINITY, f64::max));
                judge(cells, &|x| (lo - room - x).max(x - hi - room))
            }
            Test::NoMore(a, b) => plain(get(a) <= get(b)),
            Test::Same { a, b, .. } if [a, b].iter().any(|c| get(c).is_nan() && self.model.get(&self.start, **c).is_nan()) => Found { outcome: Outcome::Untested, ..plain(true) },
            Test::Same { a, b, room } => plain((get(a) - get(b)).abs() < *room),
            Test::Limits => {
                let all = self.out_of_limits(s);
                let first = all.first().map(|&c| self.model.cell(c));
                Found { first: first.map(|c| c.label.clone()), worst: all.first().map_or(f64::NAN, get), ..plain(all.is_empty()) }
            }
            Test::Enough { cells, names } => {
                let without: Vec<&str> = cells.iter().zip(names).filter(|(c, _)| get(c).is_nan()).map(|(_, n)| n.as_str()).collect();
                let mut words = format!("{} of {}", cells.len() - without.len(), cells.len());
                if !without.is_empty() {
                    words += &format!(", without {}", without.join(" and "));
                }
                Found { words, ..plain(without.is_empty()) }
            }
            Test::Told(outcome, words) => Found { outcome: *outcome, words: words.clone(), ..plain(true) },
        }
    }

    /// Everything that deserves a look, and what was found.
    pub fn questions(&self, s: &State) -> Vec<(Check, Found)> {
        let asked = self.checks().into_iter().filter(|c| c.area != Area::Filings);
        asked.map(|c| { let f = self.look_at(s, &c); (c, f) }).filter(|x| x.1.outcome == Outcome::Look).collect()
    }

    /// What was found, in a few words.
    pub fn said(&self, check: &Check, found: &Found) -> String {
        let unit = match &check.test {
            Test::Near { cells, .. } | Test::AtLeast { cells, .. } | Test::Like { cells, .. } => cells.first().map(|&c| self.model.cell(c).unit),
            _ => None,
        };
        let figure = |x: f64| match unit {
            Some(Unit::Percent) => format!("{:.1}%", x * 100.0),
            Some(Unit::Money) => format!("{:.0} million", x / 1e6),
            _ => format!("{x:.2}"),
        };
        match (&found.first, found.worst.is_nan()) {
            _ if !found.words.is_empty() => found.words.clone(),
            (Some(first), false) if unit.is_some() => format!("first in {first}, at worst {}", figure(found.worst)),
            (Some(first), _) => first.clone(),
            (None, _) => "no".into(),
        }
    }

    /// Whether every forecast month has sales and running costs, as any real business does.
    pub(crate) fn could_operate(&self, s: &State) -> bool {
        self.ahead("Revenue").iter().chain(&self.ahead("OtherCosts")).all(|&c| self.model.get(s, c) >= 0.0)
    }
}
