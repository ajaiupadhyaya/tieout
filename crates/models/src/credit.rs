//! A lender's view: how much debt the company carries, how much it could, what a bad
//! few years would do to it, and who would be paid if it failed.

use tieout_data::Line;
use tieout_engine::{CellId, Expr, Unit, if_gt, lookup, max, min, sum};

use crate::capital::Capital;
use crate::company::{CompanyModel, Work};
use crate::forecast::Plan;

/// Altman's score for listed manufacturers (1968). Working capital, retained earnings and
/// operating income over assets; market value of equity over liabilities; sales over assets.
pub const ALTMAN_Z: [f64; 5] = [1.2, 1.4, 3.3, 0.6, 1.0];

/// Altman's score for other companies (1995): no sales, and equity at book value.
pub const ALTMAN_Z2: [f64; 4] = [6.56, 3.26, 6.72, 1.05];

/// Each part times its weight, added up.
pub fn weighted<const N: usize>(parts: [Expr; N], weights: [Expr; N]) -> Expr {
    sum(parts.into_iter().zip(weights).map(|(x, w)| x * w))
}

/// Earnings over interest. A profit with nothing to pay counts as the best there is; a loss
/// with nothing to pay has no cover to speak of.
pub fn cover(earned: impl Into<Expr>, interest: impl Into<Expr>, most: CellId) -> Expr {
    let (e, i) = (earned.into(), interest.into());
    if_gt(max(i.clone(), e.clone()), 0.0, e.clone() / max(i, e / most), f64::NAN)
}

/// Years a downturn takes to fade, in a straight line.
pub(crate) const RECOVERY: f64 = 3.0;

/// The worst single year of the past ten, as a fall below plan. Each has the reason for its size.
pub(crate) struct Downturn {
    /// The forecast year it starts in, counted from zero.
    pub begins: usize,
    pub fall: (f64, String),
    pub squeeze: (f64, String),
}

impl Work<'_> {
    /// The default spread that goes with a coverage ratio.
    pub fn spread_at(&self, coverage: impl Into<Expr>) -> Option<Expr> {
        let (floors, spreads) = self.scale.clone()?;
        Some(lookup(max(coverage, floors[0]), floors, spreads))
    }

    /// Returns the actual years shown beside the forecast, or `None` without EBITDA to lend against.
    pub fn credit(&mut self, cap: &Capital, plan: &Plan, sic: u32) -> Option<Vec<String>> {
        use Unit::*;
        let (ebitda, ebit) = (self.find("Ebitda", "LTM")?, self.line(Line::OperatingIncome, "LTM")?);
        let bs = self.label(self.balance);
        let last = self.label(self.s.last_annual());
        let actual: Vec<String> = self.recent(3).into_iter().map(|c| self.label(c)).collect();
        let most = self.cells["CoverCap"];

        // Ratios, year by year.
        for p in actual.iter().chain(&plan.labels) {
            let here = Some(p.as_str());
            let (Some(e), Some(debt)) = (self.find("Ebitda", p), self.debt(p)) else { continue };
            let debt = self.find("Revolver", p).map_or(debt.clone(), |r| debt + r);
            let debt = self.formula("Borrowings", here, "Borrowings", Money, "short and long-term debt, with any revolver", debt);
            self.formula("DebtToEbitda", here, "Debt ÷ EBITDA", Multiple, "", if_gt(e, 0.0, debt / e, f64::NAN));
            if let Some(i) = self.line(Line::InterestExpense, p) {
                self.formula("EbitdaCoverage", here, "EBITDA ÷ interest", Multiple, "capped at 100", cover(e, i, most));
                if let Some(oi) = self.line(Line::OperatingIncome, p)
                    && self.scale.is_some()
                {
                    let covered = self.formula("RatedCoverage", here, "Operating income ÷ interest, capped", Multiple, "what the rating scale is read at", cover(oi, i, most));
                    let spread = self.spread_at(covered).expect("there is a scale");
                    self.formula("ImpliedSpread", here, "Spread implied by coverage", Percent, "from the rating that goes with operating income over interest", spread);
                }
                if let Some(t) = self.line(Line::IncomeTax, p) {
                    self.formula("FundsToDebt", here, "Operating funds ÷ debt", Percent, "EBITDA less interest and tax, over borrowings", if_gt(debt, 0.0, (e - i - t) / debt, f64::NAN));
                }
            }
            if let (Some(cfo), Some(capex)) = (self.line(Line::OperatingCash, p), self.line(Line::Capex, p)) {
                self.formula("FlowToDebt", here, "Operating cash less capital expenditure ÷ debt", Percent, "cash from operations less capital expenditure, over borrowings", if_gt(debt, 0.0, (cfo + capex) / debt, f64::NAN));
            }
            if let Some(q) = self.line(Line::ParentEquity, p) {
                self.formula("DebtToCapital", here, "Debt ÷ capital", Percent, "borrowings over borrowings and book equity", if_gt(debt + q, 0.0, debt / (debt + q), f64::NAN));
            }
        }

        // Altman's scores, with twelve months of profit and the latest balance sheet.
        let maker = (2000..4000).contains(&sic);
        let on = |w: &Self, l: Line| w.line(l, &bs);
        if let (Some(ca), Some(cl), Some(re), Some(ta), Some(tl), Some(eq), Some(rev)) = (
            on(self, Line::CurrentAssets), on(self, Line::CurrentLiabilities), on(self, Line::RetainedEarnings), on(self, Line::TotalAssets),
            on(self, Line::TotalLiabilities), on(self, Line::ParentEquity), self.line(Line::Revenue, "LTM"),
        ) {
            let market_cap = self.cells["MarketCap"];
            let mut part = |key, label, e: Expr| Expr::from(self.formula(key, None, label, Percent, "", e));
            let working = part("AltmanWorking", "Working capital ÷ assets", (ca - cl) / ta);
            let retained = part("AltmanRetained", "Retained earnings ÷ assets", re / ta);
            let profit = part("AltmanProfit", "Operating income ÷ assets", ebit / ta);
            let market = part("AltmanMarket", "Market equity ÷ liabilities", market_cap / tl);
            let sales = part("AltmanSales", "Sales ÷ assets", rev / ta);
            let book = part("AltmanBook", "Book equity ÷ liabilities", eq / tl);
            let mut weight = |set: &str, what: &str, x: f64| Expr::from(self.given(&format!("Weight{what}{set}"), None, &format!("Altman Z{}, weight on {}", if set == "2" { "″" } else { "" }, match what {
                "Working" => "working capital",
                "Retained" => "retained earnings",
                "Profit" => "operating income",
                "Sales" => "sales",
                _ => "equity",
            }), Number, if set == "2" { "Altman 1995" } else { "Altman 1968" }, x));
            let [a, b, c, d, e] = ALTMAN_Z;
            let old = [weight("", "Working", a), weight("", "Retained", b), weight("", "Profit", c), weight("", "Equity", d), weight("", "Sales", e)];
            let [a, b, c, d] = ALTMAN_Z2;
            let new = [weight("2", "Working", a), weight("2", "Retained", b), weight("2", "Profit", c), weight("2", "Equity", d)];
            let read = |yes: bool| if yes { "the one to read for this company" } else { "for comparison" };
            self.formula("AltmanZ", None, "Altman Z, manufacturers", Number, &format!("Altman 1968; {}: below 1.81 is distress, above 2.99 is safe", read(maker)), weighted([working.clone(), retained.clone(), profit.clone(), market, sales], old));
            self.formula("AltmanZ2", None, "Altman Z″, other companies", Number, &format!("Altman 1995; {}: below 1.10 is distress, above 2.60 is safe", read(!maker)), weighted([working, retained, profit, book], new));
        }

        // How much debt it could carry.
        let bbb = self.market.spreads.as_ref().and_then(|t| t.value.rows.iter().find(|r| r.1.ends_with("/BBB")).map(|r| (r.0, r.2)));
        let turns = self.input("TargetLeverage", None, "Most debt ÷ EBITDA", Multiple, "default: 3.5 times, a usual limit for an investment-grade rating", 3.5);
        let least = self.input("TargetCoverage", None, "Least interest cover", Multiple, "operating income over interest; default: where a BBB rating starts in Damodaran's table", bbb.map_or(f64::NAN, |x| x.0));
        let margin = self.input("CapacitySpread", None, "Spread at that rating", Percent, "default: the BBB spread in Damodaran's table", bbb.map_or(f64::NAN, |x| x.1));
        let rate = self.formula("CapacityRate", None, "Interest rate at that rating", Percent, "", cap.risk_free + margin);
        let by_turns = self.formula("CapacityByLeverage", None, "Debt that EBITDA allows", Money, "", turns * ebitda);
        let by_cover = self.formula("CapacityByCoverage", None, "Debt that coverage allows", Money, "the debt whose interest is covered exactly as asked", ebit / least / rate);
        let capacity = self.formula("DebtCapacity", None, "Debt capacity", Money, "the lower of the two, and nothing on a loss", max(min(by_turns, by_cover), 0.0));
        self.formula("DebtRoom", None, "Room for more debt", Money, "capacity less debt and finance leases today", capacity - cap.debt);

        self.downside(cap, plan, &last);
        self.recovery(cap, plan, &bs);
        Some(actual)
    }

    /// The worst single year of the past ten, by name, and when the like of it could come.
    pub fn downturn(&self, labels: &[String]) -> Downturn {
        let years = self.recent(10);
        let profit = if self.s.template == tieout_data::Template::Bank { Line::PretaxIncome } else { Line::OperatingIncome };
        let worst = |of: &dyn Fn(&Self, usize) -> Option<f64>| {
            (1..years.len()).filter_map(|i| Some((of(self, i)?, self.label(years[i])))).filter(|x| x.0.is_finite()).max_by(|a, b| a.0.total_cmp(&b.0))
        };
        let revenue = |w: &Self, i: usize| w.past(Line::Revenue, years[i]);
        let margin = |w: &Self, i: usize| Some(w.past(profit, years[i])? / revenue(w, i)?);
        let fall = worst(&|w, i| Some(1.0 - revenue(w, i)? / revenue(w, i - 1)?));
        let squeeze = worst(&|w, i| Some(margin(w, i - 1)? - margin(w, i)?));
        // A year already half over can no longer turn out that badly.
        let begins = usize::from(labels.len() > 1 && self.s.year_to_date().is_some_and(|c| (self.s.column(c).end - self.s.column(c).start).num_days() > 170));
        let pick = |x: Option<(f64, String)>, least: f64, most: f64, unit: &str| match x {
            Some((v, p)) if v > most => (most, format!("{:.0}{unit}, a severe recession; {p} was worse still, by {:.0}{unit}", 100.0 * most, 100.0 * v)),
            Some((v, p)) if v > least => (v, format!("as in {p}, the worst of the past ten years")),
            _ => (least, format!("{:.0}{unit}, because no year of the past ten was that bad", 100.0 * least)),
        };
        Downturn { begins, fall: pick(fall, 0.10, 0.30, "%"), squeeze: pick(squeeze, 0.03, 0.15, " points") }
    }

    /// The plan again after a shock that fades: what it does to profit, cash and cover.
    fn downside(&mut self, cap: &Capital, plan: &Plan, last: &str) {
        use Unit::*;
        let Downturn { begins, fall, squeeze } = self.downturn(&plan.labels);
        let when = format!("in {}", plan.labels[begins]);
        let fall = self.input("DownsideRevenue", None, "Revenue below plan", Percent, &format!("{when}; default: {}", fall.1), fall.0);
        let squeeze = self.input("DownsideMargin", None, "Margin below plan", Percent, &format!("{when}; default: {}", squeeze.1), squeeze.0);
        let cut = self.input("DownsideCapex", None, "Investment put off", Percent, &format!("{when}; default: a quarter, a judgement"), 0.25);
        let span = self.input("DownsideYears", None, "Years to recover", Number, "default: three, in a straight line", RECOVERY);

        let starts = self.given("StressStart", None, "Forecast year the downturn starts in", Number, "the first one, or the second when the first is mostly over", (begins + 1) as f64);
        let most = self.cells["CoverCap"];

        let floor = self.cells["MinimumCash"];
        // Each line as last reported. When the first year is mostly over, the downturn starts there.
        // When it has only begun, it starts at the year end, and what was bought back and borrowed
        // since is added below: that cannot be undone.
        let filed = self.s.year_to_date().map(|c| self.label(c));
        let latest = |w: &Self, l: Line| filed.as_ref().and_then(|q| w.line(l, q)).or_else(|| w.line(l, last)).map(Expr::from);
        let (cash_lines, debt_lines) = ([Line::Cash, Line::ShortInvestments], [Line::ShortDebt, Line::LongDebt]);
        let total = |w: &Self, lines: [Line; 2]| lines.into_iter().filter_map(|l| latest(w, l)).reduce(|a, b| a + b);
        let (cash, note) = if begins > 0 {
            (total(self, cash_lines), "cash and short-term investments as last reported; the rest of this year is left out")
        } else {
            (Some(self.or_zero(Line::Cash, last) + self.or_zero(Line::ShortInvestments, last)), "cash and short-term investments at the last year end")
        };
        let mut cash = Expr::from(self.formula("StressOpeningCash", None, "Cash at the start", Money, note, cash.unwrap_or(Expr::Num(0.0))));
        // Debt in a form the app cannot read is whatever was typed for it, not nothing.
        let owed = total(self, debt_lines).unwrap_or(cap.debt.into());
        let owed = Expr::from(self.formula("StressOpeningDebt", None, "Debt at the start", Money, "short and long-term debt as last reported", owed));
        let done = filed.as_ref().filter(|_| begins == 0).map(|q| {
            let more = self.debt(last).map_or(Expr::Num(0.0), |d| owed.clone() - d);
            (format!("already in the report for {q}, before the downturn"), self.or_zero(Line::Buybacks, q) + more)
        });
        let mut drawn = Expr::Num(0.0);
        let start = if begins > 0 { plan.labels[0].as_str() } else { last };
        let mut working = self.find("NetOperating", start).map_or(Expr::Num(0.0), Expr::from);
        let (mut need, mut peak, mut least) = (vec![], vec![], vec![]);
        for (i, p) in plan.labels.iter().enumerate().skip(begins) {
            let here = Some(p.as_str());
            let of = |w: &Self, k: &str| w.find(k, p).unwrap_or_else(|| panic!("the plan has {k}"));
            // What is reported can no longer turn out worse.
            let fades = max(1.0 - (of(self, "YearCount") - starts) / span, 0.0);
            let open = plan.rest.as_ref().filter(|_| i == 0).map(|r| self.find("Revenue", &r.left).expect("the months left have sales") / of(self, "Revenue"));
            let open = open.or_else(|| self.find("StillOpen", p).filter(|_| i == 0).map(Expr::from));
            let (note, fades) = match open {
                Some(x) => ("for the part of the year's sales not yet reported", fades * x),
                None => ("", fades),
            };
            let left = self.formula("StressLeft", here, "Shock left", Percent, note, fades);
            let plan_revenue = of(self, "Revenue");
            let revenue = self.formula("StressRevenue", here, "Revenue", Money, "", plan_revenue * (1.0 - fall * left));
            let ebitda = self.formula("StressEbitda", here, "EBITDA", Money, "the plan's margin less the squeeze, on lower revenue", revenue * (of(self, "Ebitda") / plan_revenue - squeeze * left));
            // On opening balances, so that the downside needs no loop of its own.
            let interest = self.formula("StressInterest", here, "Interest paid", Money, "on debt at the start of the year; planned borrowing and buybacks stop, so later on it can be less than planned", of(self, "DebtRate") * (owed.clone() + drawn.clone()));
            let earned = of(self, "CashYield") * max(cash.clone(), 0.0);
            let profit = ebitda - of(self, "Depreciation");
            let tax = self.formula("StressTax", here, "Tax paid", Money, "none on a loss", of(self, "TaxRate") * max(profit.clone() - interest + earned.clone(), 0.0));
            let share = Expr::from(revenue) / plan_revenue;
            let now = self.find("NetOperating", p).map_or(Expr::Num(0.0), |n| n * share.clone());
            let released = self.formula("StressWorking", here, "Working capital released", Money, "working capital moves with revenue", working.clone() - now.clone());
            let capex = self.formula("StressCapex", here, "Capital expenditure", Money, "", of(self, "Capex") * (1.0 - cut * left));
            let stock = self.or_zero(Line::StockComp, p) * share;
            let paid = self.formula("StressDividends", here, "Dividends", Money, "as planned; buybacks stop", of(self, "Dividends"));
            let mut flows = vec![ebitda + stock - tax - interest + earned, capex.into(), released.into(), paid.into()];
            if let Some((note, e)) = done.as_ref().filter(|_| i == 0) {
                flows.push(self.formula("StressFiled", here, "Loans less buybacks so far", Money, note, e.clone()).into());
            }
            let flow = self.formula("StressFlow", here, "Cash flow after dividends", Money, "", sum(flows));
            // Borrow only to keep cash at its floor, and repay as soon as there is more.
            let rest = cash.clone() + flow - drawn.clone();
            let keep = if i == begins { min(floor, cash.clone()) } else { min(floor, self.cells["StressOpeningCash"]) };
            let borrowed = self.formula("StressBorrowing", here, "New borrowing outstanding", Money, "what keeps cash at its minimum, repaid as soon as it can be", max(keep - rest.clone(), 0.0));
            let after = self.formula("StressCash", here, "Cash", Money, "", rest + borrowed);
            let debt = owed.clone() + borrowed;
            let turns = self.formula("StressLeverage", here, "Debt ÷ EBITDA", Multiple, "", if_gt(ebitda, 0.0, debt / ebitda, f64::NAN));
            let covered = self.formula("StressCoverage", here, "Operating income ÷ interest", Multiple, "capped at 100", cover(profit, interest, most));
            if let Some(e) = self.spread_at(covered) {
                self.formula("StressSpread", here, "Spread implied by coverage", Percent, "", e);
            }
            need.push(Expr::from(borrowed));
            peak.push(Expr::from(turns));
            least.push(Expr::from(covered));
            (cash, drawn, working) = (after.into(), borrowed.into(), now);
        }
        let fold = |v: Vec<Expr>, f: fn(Expr, Expr) -> Expr| v.into_iter().reduce(f).expect("a plan has years");
        self.formula("CashNeed", None, "Most it would have to borrow", Money, "highest new borrowing in any year of the downside", fold(need, |a, b| max(a, b)));
        self.formula("PeakLeverage", None, "Highest debt ÷ EBITDA", Multiple, "an error when EBITDA turns negative", fold(peak, |a, b| max(a, b)));
        let worst = self.formula("WorstCoverage", None, "Lowest interest cover", Multiple, "operating income over interest", fold(least, |a, b| min(a, b)));
        if let Some(e) = self.spread_at(worst) {
            self.formula("WorstSpread", None, "Spread at the lowest cover", Percent, "", e);
        }
    }

    /// Who is paid if it fails: absolute priority, nothing to a class before the one above is whole.
    fn recovery(&mut self, cap: &Capital, plan: &Plan, bs: &str) {
        use Unit::*;
        use rust_decimal::prelude::ToPrimitive;
        let capex = self.line(Line::Capex, &plan.labels[0]).expect("the plan has it");
        let interest = self.cells["CoverageInterest"];
        let needed = self.input("DistressCapex", None, "Investment it cannot put off", Percent, "of the plan's; default: three quarters, a judgement", 0.75);
        let ebitda = self.formula("DistressEbitda", None, "EBITDA on failing", Money, "a company fails when EBITDA no longer pays its interest and the investment it cannot put off", interest - needed * capex);
        let times = self.input("DistressMultiple", None, "Multiple a buyer would pay", Multiple, "EV ÷ EBITDA; default: 5 times, a usual starting point for lenders", 5.0);
        let value = self.formula("DistressValue", None, "Value on failing", Money, "", ebitda * times);
        let share = self.input("AdminShare", None, "Cost of bankruptcy", Percent, "paid before anyone else; default: 5%", 0.05);
        let costs = self.formula("AdminCosts", None, "Costs paid", Money, "", value * share);

        let end = self.s.column(self.balance).end;
        let tagged = ["SecuredDebt"].iter().find_map(|t| self.s.facts().instant(t, end)).and_then(|f| f.val.to_f64());
        let leases = self.opening(Line::FinanceLeases, bs).and_then(|_| self.past(Line::FinanceLeases, self.balance).or_else(|| self.past(Line::FinanceLeases, self.s.last_annual())));
        let note = match (tagged, leases) {
            (Some(_), _) => "default: secured debt and finance leases in the latest balance sheet",
            (None, Some(_)) => "default: finance leases only; filings rarely tag other secured debt, so take it from the debt note",
            _ => "default: none; filings rarely tag secured debt, so take it from the debt note",
        };
        let secured = self.input("SecuredDebt", None, "Secured debt", Money, note, tagged.unwrap_or(0.0) + leases.unwrap_or(0.0));
        let secured = self.formula("SecuredClaim", None, "Secured claims", Money, "", min(secured, cap.debt));
        let trade = self.formula("TradeClaims", None, "Suppliers and landlords", Money, "accounts payable to suppliers and long-term operating leases, which rank with unsecured debt; accrued costs are left out", self.opening(Line::Payables, bs).map_or(Expr::Num(0.0), Expr::from) + self.or_zero(Line::LeaseLiabilities, bs));
        let unsecured = self.formula("UnsecuredClaims", None, "Unsecured claims", Money, "other debt, suppliers and landlords", cap.debt - secured + trade);
        let first = self.formula("PaidSecured", None, "Paid to secured lenders", Money, "", min(value - costs, secured));
        let second = self.formula("PaidUnsecured", None, "Paid to unsecured creditors", Money, "", min(value - costs - first, unsecured));
        self.formula("LeftForOwners", None, "Left for shareholders", Money, "above zero, it would be worth more than it owes even then: more likely sold or refinanced than failed", value - costs - first - second);
        self.formula("SecuredRecovery", None, "Secured lenders recover", Percent, "", if_gt(secured, 0.0, first / secured, f64::NAN));
        self.formula("UnsecuredRecovery", None, "Unsecured creditors recover", Percent, "", if_gt(unsecured, 0.0, second / unsecured, f64::NAN));
        let usual = self.input("UsualRecovery", None, "Recovery that spreads assume", Percent, "default: 40%, the convention for unsecured bonds", 0.40);
        let spread = self.cells["DebtSpread"];
        self.formula("DefaultRate", None, "Yearly chance of default in the spread", Percent, "spread over what is lost; includes a reward for risk, so it is above the rate at which such companies really fail", spread / (1.0 - Expr::from(usual)));
    }
}

impl CompanyModel {
    /// The rating that goes with a coverage ratio.
    pub fn rating(&self, coverage: f64) -> Option<&str> {
        let i = self.ratings.partition_point(|r| r.0 <= coverage);
        (!coverage.is_nan() && !self.ratings.is_empty()).then(|| self.ratings[i.saturating_sub(1)].1.as_str())
    }
}
