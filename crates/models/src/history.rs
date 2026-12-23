use tieout_data::{Col, ColumnKind, How, Line, Section};
use tieout_engine::{Expr, Unit, if_gt, sum};

use crate::company::Work;

pub(crate) fn unit_of(l: Line) -> Unit {
    match l {
        Line::DilutedEps | Line::OptionsStrike => Unit::PerShare,
        Line::DilutedShares | Line::SharesOutstanding | Line::OptionsOutstanding | Line::UnvestedShares => Unit::Shares,
        _ => Unit::Money,
    }
}

/// Assets and liabilities that belong to running the business, as opposed to
/// financing it or investing spare cash.
pub(crate) const OPERATING_ASSETS: [Line; 5] =
    [Line::Receivables, Line::Inventory, Line::OtherCurrentAssets, Line::LeaseAssets, Line::OtherAssets];
pub(crate) const OPERATING_LIABILITIES: [Line; 4] =
    [Line::Payables, Line::OtherCurrentLiabilities, Line::LeaseLiabilities, Line::OtherLiabilities];

impl Work<'_> {
    pub fn history(&mut self) {
        let s = self.s;
        for c in s.columns() {
            let p = self.label(c);
            for &l in Line::ALL {
                if let Some(x) = s.get(l, c)
                    && x.how != How::Remainder
                {
                    self.filed(l.key(), Some(&p), l.label(), unit_of(l), &x.clone());
                }
            }
            // Remainders are formulas, so tracing one shows the total and what was named.
            for (total, parts) in s.subtotals() {
                for &(l, sign) in parts {
                    if s.get(l, c).is_none_or(|x| x.how != How::Remainder) {
                        continue;
                    }
                    let mut e = Expr::from(self.line(total, &p).expect("a remainder has a total"));
                    for &(o, other) in parts.iter().filter(|x| x.0 != l) {
                        if let Some(o) = self.line(o, &p) {
                            e = if other > 0 { e - o } else { e + o };
                        }
                    }
                    let e = if sign > 0 { e } else { -e };
                    let note = format!("{} not explained by the lines above", total.label());
                    self.formula(l.key(), Some(&p), l.label(), unit_of(l), &note, e);
                }
            }
            if s.column(c).kind != ColumnKind::PriorYearToDate {
                self.net_operating_assets(&p);
            }
            self.profit_measures(&p);
        }
        let years: Vec<String> = s.annual().map(|c| self.label(c)).collect();
        for (i, p) in years.iter().enumerate() {
            self.ratios(p, i.checked_sub(1).map(|j| years[j].as_str()));
        }
        self.last_twelve_months();
    }

    /// Working capital, leases and other operating items, net.
    pub fn net_operating_assets(&mut self, p: &str) {
        let mut e = vec![];
        e.extend(OPERATING_ASSETS.iter().filter_map(|&l| self.line(l, p).map(Expr::from)));
        e.extend(OPERATING_LIABILITIES.iter().filter_map(|&l| self.line(l, p).map(|c| -c)));
        if !e.is_empty() {
            self.formula("NetOperating", Some(p), "Net working capital & other", Unit::Money, "operating assets less operating liabilities, without fixed assets, goodwill, cash or debt", sum(e));
        }
        let fixed: Vec<Expr> = [Line::Ppe, Line::Goodwill, Line::Intangibles].iter().filter_map(|&l| self.line(l, p).map(Expr::from)).collect();
        if let Some(n) = self.find("NetOperating", p) {
            self.formula("InvestedCapital", Some(p), "Invested capital", Unit::Money, "", sum(fixed.into_iter().chain([n.into()])));
        }
    }

    pub fn profit_measures(&mut self, p: &str) {
        if let (Some(oi), Some(da)) = (self.line(Line::OperatingIncome, p), self.line(Line::Depreciation, p)) {
            self.formula("Ebitda", Some(p), "EBITDA", Unit::Money, "operating income plus depreciation and amortization", oi + da);
        }
    }

    /// The analysis lines, for actual and forecast years alike.
    pub fn ratios(&mut self, p: &str, before: Option<&str>) {
        let Some(rev) = self.line(Line::Revenue, p) else { return };
        let pct = Unit::Percent;
        if let Some(b) = before.and_then(|b| self.line(Line::Revenue, b)) {
            self.formula("Growth", Some(p), "Revenue growth", pct, "", rev / b - 1.0);
        }
        if let Some(c) = self.line(Line::CostOfRevenue, p) {
            self.formula("GrossMargin", Some(p), "Gross margin", pct, "", (rev - c) / rev);
        }
        let Some(oi) = self.line(Line::OperatingIncome, p) else { return };
        self.formula("OperatingMargin", Some(p), "Operating margin", pct, "", oi / rev);
        if let Some(ni) = self.line(Line::NetIncome, p) {
            self.formula("NetMargin", Some(p), "Net margin", pct, "", ni / rev);
            if let (Some(a), Some(e)) = (self.line(Line::TotalAssets, p), self.line(Line::ParentEquity, p)) {
                self.formula("AssetTurn", Some(p), "Asset turnover", Unit::Multiple, "", rev / a);
                self.formula("EquityMultiplier", Some(p), "Assets ÷ equity", Unit::Multiple, "", a / e);
                self.formula("ReturnOnEquity", Some(p), "Return on equity", pct, "net margin × asset turnover × assets ÷ equity (DuPont); an error when equity is negative", if_gt(e, 0.0, ni / e, f64::NAN));
            }
            if let (Some(cfo), Some(capex)) = (self.line(Line::OperatingCash, p), self.line(Line::Capex, p)) {
                self.formula("CashConversion", Some(p), "Free cash flow ÷ net income", pct, "cash from operations less capital expenditure, over net income", if_gt(ni, 0.0, (cfo + capex) / ni, f64::NAN));
                if let Some(a) = self.line(Line::TotalAssets, p) {
                    self.formula("Accruals", Some(p), "Accruals ÷ assets", pct, "net income less cash from operations, over total assets; persistently high values are a warning about earnings quality", (ni - cfo) / a);
                }
            }
        }
        if let (Some(ic), Some(tax), Some(pre)) = (self.find("InvestedCapital", p), self.line(Line::IncomeTax, p), self.line(Line::PretaxIncome, p)) {
            let rate = if_gt(pre, 0.0, tax / pre, 0.0);
            self.formula("ReturnOnCapital", Some(p), "Return on invested capital", pct, "operating income after tax, over invested capital", if_gt(ic, 0.0, oi * (1.0 - rate) / ic, f64::NAN));
        }
        let cost = self.line(Line::CostOfRevenue, p).unwrap_or(rev);
        for (l, key, name, base) in [
            (Line::Receivables, "ReceivableDays", "Receivable days", rev),
            (Line::Inventory, "InventoryDays", "Inventory days", cost),
            (Line::Payables, "PayableDays", "Payable days", cost),
        ] {
            // In forecast years the days are the assumption and the balance follows.
            if self.find(key, p).is_none()
                && let Some(x) = self.line(l, p)
            {
                self.formula(key, Some(p), name, Unit::Days, "", x / base * 365.0);
            }
        }
        if let (Some(e), Some(debt)) = (self.find("Ebitda", p), self.debt(p)) {
            let revolver = self.find("Revolver", p).map_or(Expr::Num(0.0), Expr::from);
            let cash = self.or_zero(Line::Cash, p) + self.or_zero(Line::ShortInvestments, p);
            self.formula("Leverage", Some(p), "Net debt ÷ EBITDA", Unit::Multiple, "", if_gt(e, 0.0, (debt + revolver - cash) / e, f64::NAN));
        }
        if let Some(i) = self.line(Line::InterestExpense, p) {
            self.formula("Coverage", Some(p), "Operating income ÷ interest", Unit::Multiple, "", oi / i);
        }
    }

    /// Reported borrowings, or `None` if the filing gives no usable figure.
    pub fn debt(&self, p: &str) -> Option<Expr> {
        let v: Vec<Expr> = [Line::ShortDebt, Line::LongDebt].iter().filter_map(|&l| self.line(l, p).map(Expr::from)).collect();
        (!v.is_empty()).then(|| sum(v))
    }

    fn last_twelve_months(&mut self) {
        let year = self.label(self.s.last_annual());
        let ytd = self.s.year_to_date().map(|c| self.label(c));
        let prior = self.s.prior_year_to_date().map(|c| self.label(c));
        let lines = Line::ALL.iter().filter(|l| matches!(l.section(), Section::Income | Section::CashFlow) && unit_of(**l) == Unit::Money);
        for &l in lines {
            let Some(y) = self.line(l, &year) else { continue };
            let parts = ytd.as_ref().zip(prior.as_ref()).and_then(|(a, b)| self.line(l, a).zip(self.line(l, b)));
            match (parts, &ytd) {
                (Some((now, then)), _) => {
                    self.formula(l.key(), Some("LTM"), l.label(), Unit::Money, "last full year, plus this year to date, less the same months a year earlier", y + now - then);
                }
                (None, None) => {
                    self.formula(l.key(), Some("LTM"), l.label(), Unit::Money, "the last full year; nothing newer has been filed", y);
                }
                _ => {}
            }
        }
        self.profit_measures("LTM");
    }

    pub fn recent(&self, n: usize) -> Vec<Col> {
        let mut v: Vec<Col> = self.s.annual().rev().take(n).collect();
        v.reverse();
        v
    }

    /// Mean of a yearly ratio over the last three years in which it exists.
    pub fn mean(&self, f: impl Fn(&Self, Col) -> Option<f64>) -> Option<f64> {
        let v: Vec<f64> = self.recent(3).into_iter().filter_map(|c| f(self, c)).filter(|x| x.is_finite()).collect();
        (!v.is_empty()).then(|| v.iter().sum::<f64>() / v.len() as f64)
    }

    pub fn mean_share(&self, l: Line, of: Line) -> Option<f64> {
        self.mean(|w, c| Some(w.past(l, c)? / w.past(of, c)?))
    }

    /// Standard deviations of growth and operating margin over the reported years.
    pub fn volatility(&self) -> (f64, f64) {
        let years = self.recent(10);
        let growth: Vec<f64> = years.windows(2).filter_map(|w| Some(self.past(Line::Revenue, w[1])? / self.past(Line::Revenue, w[0])? - 1.0)).collect();
        let margin: Vec<f64> = years.iter().filter_map(|&c| Some(self.past(Line::OperatingIncome, c)? / self.past(Line::Revenue, c)?)).collect();
        let sd = |v: &[f64]| {
            if v.len() < 3 {
                return 0.02;
            }
            let m = v.iter().sum::<f64>() / v.len() as f64;
            (v.iter().map(|x| (x - m).powi(2)).sum::<f64>() / (v.len() - 1) as f64).sqrt()
        };
        (sd(&growth), sd(&margin))
    }
}
