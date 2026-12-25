//! The first forecast year when part of it is already reported: what was filed stays as it is,
//! and only the months after it are forecast. Balances open from the latest report.

use tieout_data::Line;
use tieout_engine::{CellId, Expr, Unit};

use crate::company::Work;
use crate::history::unit_of;
use crate::layout::in_stub;

/// Names of the periods that make up the last fiscal year and the first one forecast.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rest {
    /// The months reported, as in `9M FY26`, and those left, as in `Q4 FY26E`.
    pub filed: String,
    pub left: String,
    /// The same two parts of the year before.
    pub before: String,
    pub then: String,
    /// The two whole years.
    pub year: String,
    pub last: String,
}

/// What to call the months of a year that come after the first few.
fn months_left(filed: &str) -> &'static str {
    match filed.split('M').next().and_then(|n| n.parse().ok()) {
        Some(9u32) => "Q4",
        Some(6) => "H2",
        Some(3) => "Q2-Q4",
        _ => "Rest",
    }
}

impl Work<'_> {
    /// The parts of the first forecast year, `year`, if a quarterly report gives enough of it to go on from.
    pub fn rest_of(&self, year: &str) -> Option<Rest> {
        let (now, before) = (self.s.year_to_date().filter(|&c| c == self.balance)?, self.s.prior_year_to_date()?);
        let (filed, before, last) = (self.label(now), self.label(before), self.label(self.s.last_annual()));
        let there = |lines: &[Line], p: &str| lines.iter().all(|&l| self.line(l, p).is_some());
        let whole = if self.s.template == tieout_data::Template::Bank {
            there(&[Line::NetInterestIncome, Line::Fees, Line::Revenue, Line::BankCosts, Line::Provision, Line::PretaxIncome, Line::IncomeTax, Line::NetIncomeAll, Line::NetIncome, Line::TotalAssets, Line::ParentEquity], &filed)
        } else {
            there(&[Line::Revenue, Line::OperatingIncome, Line::IncomeTax, Line::NetIncomeAll, Line::NetIncome, Line::Depreciation, Line::OperatingCash, Line::InvestingCash, Line::FinancingCash, Line::NetCashChange, Line::Cash, Line::ParentEquity], &filed)
        };
        let part = months_left(&filed);
        (whole && there(&[Line::Revenue], &before)).then(|| Rest { left: format!("{part} {year}"), then: format!("{part} {last}"), year: year.into(), filed, before, last })
    }

    /// The part of last year that followed the same months: the whole year less those months.
    pub fn rest_of_last_year(&mut self, r: &Rest) {
        let bank = self.s.template == tieout_data::Template::Bank;
        for &l in Line::ALL.iter().filter(|&&l| unit_of(l) == Unit::Money && in_stub(l.key(), bank)) {
            if let Some((year, part)) = self.line(l, &r.last).zip(self.line(l, &r.before)) {
                self.formula(l.key(), Some(&r.then), l.label(), Unit::Money, "the whole year less the months before", year - part);
            }
        }
    }

    /// What the quarterly report gives for a line. A line it leaves out is estimated, and said to be.
    pub fn so_far(&mut self, r: &Rest, l: Line, guess: Option<(Expr, &str)>) -> Option<CellId> {
        self.line(l, &r.filed).or_else(|| {
            let (e, note) = guess?;
            Some(self.formula(&format!("Estimated{}", l.key()), Some(&r.filed), l.label(), Unit::Money, &format!("an estimate, because the quarterly report leaves it out: {note}"), e))
        })
    }

    /// A line for the whole year: the part reported and the part still forecast.
    pub fn whole_year(&mut self, r: &Rest, l: Line, done: impl Into<Expr>, left: impl Into<Expr>) -> CellId {
        self.formula(l.key(), Some(&r.year), l.label(), Unit::Money, &format!("{} as reported, and {} as forecast", r.filed, r.left), done.into() + left)
    }

    /// Growth over the same months a year before, and profit over sales, for each part and the whole.
    pub fn part_ratios(&mut self, r: &Rest, profit: Line) {
        for (p, old) in [(&r.filed, Some(&r.before)), (&r.left, Some(&r.then)), (&r.year, Some(&r.last)), (&r.before, None), (&r.then, None), (&r.last, None)] {
            let Some(sales) = self.line(Line::Revenue, p) else { continue };
            if let Some(x) = old.and_then(|o| self.line(Line::Revenue, o)) {
                self.formula("PartGrowth", Some(p), "Growth on a year earlier", Unit::Percent, "", sales / x - 1.0);
            }
            if let Some(x) = self.line(profit, p) {
                self.formula("PartMargin", Some(p), &format!("{} ÷ revenue", profit.label()), Unit::Percent, "", x / sales);
            }
        }
    }
}
