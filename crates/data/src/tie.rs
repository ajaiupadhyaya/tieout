use rust_decimal::Decimal;

use crate::line::Line;
use crate::normalize::{Col, ColumnKind, Statements};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TieKind {
    BalanceSheet,
    CashFlow,
    CashRoll,
    EarningsPerShare,
}

impl TieKind {
    pub fn label(self) -> &'static str {
        match self {
            TieKind::BalanceSheet => "Assets = liabilities + equity",
            TieKind::CashFlow => "Cash flows = change in cash",
            TieKind::CashRoll => "Opening cash + change = closing cash",
            TieKind::EarningsPerShare => "Net income ÷ shares = reported EPS",
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum TieStatus {
    /// Independently reported figures agree within the filing's rounding.
    Tied,
    Broken,
    /// The filing does not give enough independent figures to test.
    Untestable(&'static str),
}

/// A test that independently reported figures agree. Computed remainders are
/// never used here, so they cannot make a statement look tied.
#[derive(Clone, Debug)]
pub struct Tie {
    pub kind: TieKind,
    pub status: TieStatus,
    pub gap: Option<Decimal>,
}

/// The unit figures are rounded to, judged from the figures themselves.
fn rounding(values: &[Decimal]) -> Decimal {
    let mut unit = Decimal::from(1_000_000);
    while unit > Decimal::ONE && values.iter().any(|v| !(v % unit).is_zero()) {
        unit /= Decimal::TEN;
    }
    unit
}

impl Statements {
    pub fn ties(&self, c: Col) -> Vec<Tie> {
        vec![self.balance(c), self.cash_flow(c), self.cash_roll(c), self.eps(c)]
    }

    /// True when nothing is broken and at least the cash flow or the balance sheet was testable.
    pub fn is_tied(&self, c: Col) -> bool {
        let t = self.ties(c);
        t.iter().all(|t| t.status != TieStatus::Broken) && t[..2].iter().any(|t| t.status == TieStatus::Tied)
    }

    fn judge(kind: TieKind, terms: &[Decimal], gap: Decimal) -> Tie {
        let slack = rounding(terms) * Decimal::from(terms.len() as u32) / Decimal::TWO;
        let status = if gap.abs() <= slack { TieStatus::Tied } else { TieStatus::Broken };
        Tie { kind, status, gap: Some(gap) }
    }

    fn balance(&self, c: Col) -> Tie {
        let kind = TieKind::BalanceSheet;
        let no = |why| Tie { kind, status: TieStatus::Untestable(why), gap: None };
        let end = self.column(c).end;
        let tag = |t: &str| self.facts().instant(t, end).map(|f| f.val);
        // Parent equity here is reported, or reported total equity less minorities.
        let (Some(assets), Some(parent)) = (tag("Assets"), self.value(Line::ParentEquity, c)) else {
            return no("no balance sheet for this period");
        };
        let mut terms = vec![assets, parent];
        terms.extend([Line::TemporaryEquity, Line::MinorityEquity].into_iter().filter_map(|l| self.value(l, c)));
        match (tag("Liabilities"), tag("LiabilitiesCurrent"), tag("LiabilitiesNoncurrent")) {
            (Some(l), ..) => terms.push(l),
            (None, Some(a), Some(b)) => terms.extend([a, b]),
            _ => return no("total liabilities not reported"),
        }
        let gap = terms[0] - terms[1..].iter().sum::<Decimal>();
        Self::judge(kind, &terms, gap)
    }

    fn cash_flow(&self, c: Col) -> Tie {
        let kind = TieKind::CashFlow;
        let parts = [Line::OperatingCash, Line::InvestingCash, Line::FinancingCash, Line::NetCashChange];
        let Some(mut terms) = parts.iter().map(|&l| self.value(l, c)).collect::<Option<Vec<_>>>() else {
            return Tie { kind, status: TieStatus::Untestable("cash flow totals not reported"), gap: None };
        };
        terms.extend(self.value(Line::CurrencyEffect, c));
        let gap = terms.iter().sum::<Decimal>() - terms[3] * Decimal::TWO;
        Self::judge(kind, &terms, gap)
    }

    fn cash_roll(&self, c: Col) -> Tie {
        let kind = TieKind::CashRoll;
        let before = match self.column(c).kind {
            ColumnKind::Annual => c.0.checked_sub(1).map(Col),
            ColumnKind::YearToDate => Some(self.last_annual()),
            ColumnKind::PriorYearToDate => None,
        };
        let cash = |c| self.value(Line::RestrictedCashTotal, c);
        match (before.and_then(cash), self.value(Line::NetCashChange, c), cash(c)) {
            (Some(open), Some(change), Some(close)) => {
                Self::judge(kind, &[open, change, close], open + change - close)
            }
            _ => Tie { kind, status: TieStatus::Untestable("no matching pair of cash balances"), gap: None },
        }
    }

    fn eps(&self, c: Col) -> Tie {
        let kind = TieKind::EarningsPerShare;
        let v = |l| self.value(l, c);
        // Earnings per share belong to common holders, after preferred dividends.
        let k = self.column(c);
        let common = ["NetIncomeLossAvailableToCommonStockholdersDiluted", "NetIncomeLossAvailableToCommonStockholdersBasic"]
            .iter()
            .find_map(|t| self.facts().duration(t, k.start, k.end))
            .map(|f| f.val);
        let (Some(ni), Some(eps), Some(shares)) = (common.or(v(Line::NetIncome)), v(Line::DilutedEps), v(Line::DilutedShares)) else {
            return Tie { kind, status: TieStatus::Untestable("no diluted earnings per share"), gap: None };
        };
        let Some(implied) = ni.checked_div(shares) else {
            return Tie { kind, status: TieStatus::Untestable("no share count"), gap: None };
        };
        let gap = implied - eps;
        // Participating awards and dilution adjustments explain small differences.
        let slack = (eps.abs() / Decimal::from(50)).max(Decimal::new(1, 2));
        let status = if gap.abs() <= slack { TieStatus::Tied } else { TieStatus::Broken };
        Tie { kind, status, gap: Some(gap) }
    }
}
