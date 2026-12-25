use tieout_data::Line;
use tieout_engine::{CellId, Expr, Unit, if_gt, max};

use crate::company::{Work, dated};

pub(crate) struct Capital {
    pub price: CellId,
    pub shares: CellId,
    pub risk_free: CellId,
    pub cost_of_equity: CellId,
    pub cost_of_debt: CellId,
    pub wacc: CellId,
    pub wacc_shift: CellId,
    pub marginal_tax: CellId,
    pub debt: CellId,
    /// Rough pre-tax cost of debt, for defaults set before the graph is evaluated.
    pub debt_rate_guess: f64,
    pub rough_wacc: f64,
}

pub(crate) struct Traded {
    pub price: CellId,
    pub risk_free: CellId,
    pub premium: CellId,
    pub regression: Option<CellId>,
    pub shares: CellId,
    /// Market value of the shares.
    pub equity: CellId,
}

pub(crate) const GAP: &str = "no source available; type a value";

impl Work<'_> {
    /// What the market says, and how many shares there are.
    pub fn traded(&mut self) -> Traded {
        use Unit::*;
        let m = self.market;
        let price = self.observed(
            "Price", "Share price", PerShare, m.quote.as_ref().map(|q| q.value.price),
            m.quote.as_ref().map_or(GAP.into(), |q| dated(&q.source, q.as_of, q.stale)),
        );
        let rf = m.curve.as_ref().map(|c| c.value.at(10.0));
        let risk_free = self.observed(
            "RiskFree", "Risk-free rate", Percent, rf,
            m.curve.as_ref().map_or(GAP.into(), |c| format!("10-year yield, {}", dated(&c.source, c.as_of, c.stale))),
        );
        let premium = self.observed(
            "EquityPremium", "Equity risk premium", Percent, m.equity_premium.as_ref().map(|e| e.value),
            m.equity_premium.as_ref().map_or(GAP.into(), |e| dated(&e.source, e.as_of, e.stale)),
        );
        let regression = m.beta.as_ref().map(|b| {
            let note = format!(
                "{}; raw {:.2} ± {:.2}, moved one third of the way to 1",
                dated(&b.source, b.as_of, b.stale), b.value.raw, b.value.error
            );
            self.observed("RegressionBeta", "Beta from share prices", Number, Some(b.value.adjusted), note)
        });
        let count = self.s.shares_outstanding();
        let shares = match &count {
            Some(x) => self.filed("BasicShares", None, "Shares outstanding", Shares, x),
            None => self.input("BasicShares", None, "Shares outstanding", Shares, GAP, f64::NAN),
        };
        let count = self.shares_at(price);
        let count = self.formula("SharesNow", None, "Shares, at today's price", Shares, "outstanding, unvested awards and in-the-money options by the treasury stock method; held flat in every forecast year", count);
        let equity = self.formula("MarketCap", None, "Market value of equity", Money, "", price * count);
        Traded { price, risk_free, premium, regression, shares, equity }
    }

    pub fn capital(&mut self) -> Capital {
        use Unit::*;
        let m = self.market;
        let Traded { price, risk_free, premium, regression, shares, equity } = self.traded();
        let rf = m.curve.as_ref().map(|c| c.value.at(10.0));
        let unlevered = self.observed(
            "UnleveredBeta", "Industry beta, unlevered", Number, m.industry.as_ref().map(|i| i.value.unlevered_beta),
            m.industry.as_ref().map_or(GAP.into(), |i| {
                format!("{}, {} firms, {}", i.value.name, i.value.firms, dated(&i.source, i.as_of, i.stale))
            }),
        );
        let marginal_tax = self.input("MarginalTax", None, "Marginal tax rate", Percent, "21% federal plus about 4% state", 0.25);

        let latest = self.label(self.balance);
        let year = self.label(self.s.last_annual());
        let interest = self.line(Line::InterestExpense, "LTM").or_else(|| self.line(Line::InterestExpense, &year));
        // Some filers bundle finance leases into debt; count them once.
        let bundled = [Line::ShortDebt, Line::LongDebt]
            .iter()
            .filter_map(|&l| self.opening(l, &latest))
            .filter_map(|c| self.sources.get(&c))
            .any(|s| s.facts.iter().any(|f| f.tag.contains("CapitalLease")));
        let leases = self.opening(Line::FinanceLeases, &latest).filter(|_| !bundled);
        let debt = match self.opening_debt(&latest) {
            Some(d) => {
                let e = leases.map_or(d.clone(), |l| d + l);
                self.formula("Debt", None, "Debt & finance leases", Money, "book value; operating leases stay in operating costs", e)
            }
            // Absent and unreported look the same in the data, so do not assume zero
            // for a company that pays interest.
            None if interest.is_some() => {
                self.warnings.push("Its debt is not reported in a form this app can read. Type it on the Capital screen to finish the valuation.".into());
                self.input("Debt", None, "Debt & finance leases", Money, "not reported in a usable form; type a value", f64::NAN)
            }
            None => self.input("Debt", None, "Debt & finance leases", Money, "none reported, and no interest expense", 0.0),
        };

        let de = self.formula("DebtToEquity", None, "Debt ÷ equity, at market", Percent, "", debt / equity);
        let relevered = self.formula("IndustryBeta", None, "Industry beta, at this leverage", Number, "Hamada: unlevered × (1 + (1 − tax) × debt ÷ equity)", unlevered * (1.0 + (1.0 - Expr::from(marginal_tax)) * de));
        let beta = match regression {
            Some(r) => {
                let few = m.industry.as_ref().is_some_and(|i| i.value.firms < 10.0);
                let (w, note) = if few {
                    (0.5, "default: half, because the industry average covers fewer than ten firms")
                } else {
                    (1.0, "default: all, because an average of many firms has far less error than one regression")
                };
                let weight = self.input("BetaWeight", None, "Weight on industry beta", Percent, note, w);
                self.formula("Beta", None, "Beta", Number, "", weight * relevered + (1.0 - Expr::from(weight)) * r)
            }
            None => self.formula("Beta", None, "Beta", Number, "industry only; no price history for a regression", relevered),
        };
        let cost_of_equity = self.formula("CostOfEquity", None, "Cost of equity", Percent, "capital asset pricing model", risk_free + beta * premium);
        self.five_factors(risk_free);

        // Rating from interest coverage.
        self.rating_scale();
        let most = self.given("CoverCap", None, "Most that interest cover can count", Multiple, "beyond this, more cover says nothing more", 100.0);
        let ebit = self.line(Line::OperatingIncome, "LTM");
        let note = match interest {
            Some(_) if self.line(Line::InterestExpense, "LTM").is_some() => "last twelve months",
            Some(_) => "last full year; the latest quarterly report does not give it",
            None => "interest is not reported, so it is estimated as debt × the risk-free rate",
        };
        let interest = interest.map_or(debt * risk_free, Expr::from);
        let mut known = None;
        let coverage = match ebit {
            Some(e) => {
                let i = self.formula("CoverageInterest", None, "Interest for coverage", Money, note, interest);
                known = Some((i, e));
                self.formula("InterestCoverage", None, "Interest coverage", Multiple, "operating income over interest, last twelve months; capped at 100, and n/a on a loss with no interest to pay", crate::credit::cover(e, i, most))
            }
            None => self.input("InterestCoverage", None, "Interest coverage", Multiple, GAP, f64::NAN),
        };
        let spread = match &m.spreads {
            Some(t) => {
                let lowest = self.scale.as_ref().expect("it was read above").0[0];
                // Without a ratio, which means a loss and no debt, the lowest rating. It weighs nothing then.
                let known = match known {
                    Some((i, e)) => if_gt(max(i, e), 0.0, coverage, lowest),
                    None => coverage.into(),
                };
                let e = self.spread_at(known).expect("there is a scale");
                let note = format!("rating implied by coverage, {}", dated(&t.source, t.as_of, t.stale));
                self.formula("DebtSpread", None, "Default spread", Percent, &note, e)
            }
            None => self.input("DebtSpread", None, "Default spread", Percent, GAP, f64::NAN),
        };
        let cost_of_debt = self.formula("CostOfDebt", None, "Cost of debt, before tax", Percent, "", risk_free + spread);
        let share = self.formula("EquityShare", None, "Equity share of capital", Percent, "at market value", equity / (equity + debt));
        let wacc_shift = self.input("WaccShift", None, "Discount rate adjustment", Percent, "your own addition to the computed rate", 0.0);
        let wacc = self.formula(
            "Wacc", None, "Cost of capital", Percent, "weighted average of equity and after-tax debt",
            share * cost_of_equity + (1.0 - Expr::from(share)) * cost_of_debt * (1.0 - Expr::from(marginal_tax)) + wacc_shift,
        );
        let base = rf.unwrap_or(0.045);
        Capital {
            price,
            shares,
            risk_free,
            cost_of_equity,
            cost_of_debt,
            wacc,
            wacc_shift,
            marginal_tax,
            debt,
            debt_rate_guess: base + 0.01,
            rough_wacc: base + m.equity_premium.as_ref().map_or(0.045, |e| e.value) * m.industry.as_ref().map_or(1.0, |i| i.value.unlevered_beta),
        }
    }

    /// The table that turns interest cover into a rating and a spread.
    fn rating_scale(&mut self) {
        let Some(t) = &self.market.spreads else { return };
        let note = dated(&t.source, t.as_of, t.stale);
        let floors = t.value.rows.iter().map(|r| self.given("RatingFloor", Some(&r.1), "Interest cover from", Unit::Multiple, &note, r.0)).collect();
        let spreads = t.value.rows.iter().map(|r| self.given("RatingSpread", Some(&r.1), "Spread", Unit::Percent, &note, r.2)).collect();
        self.scale = Some((floors, spreads));
    }

    /// Another estimate of the cost of equity, for comparison.
    pub fn five_factors(&mut self, risk_free: CellId) {
        use Unit::Percent;
        let m = self.market;
        if let Some(f) = &m.factors {
            let [mk, size, value, profit, invest] = f.value.regression.slopes[..] else { unreachable!() };
            let note = format!(
                "cross-check only; {}: market {mk:.2}, size {size:.2}, value {value:.2}, profitability {profit:.2}, investment {invest:.2}, each priced at its average since 1963; {} days",
                dated(&f.source, f.as_of, f.stale), f.value.days
            );
            let p = self.observed("FactorPremium", "Five-factor premium", Percent, Some(f.value.premium), note);
            self.formula("FactorCostOfEquity", None, "Cost of equity, five factors", Percent, "cross-check only; not used in the valuation", risk_free + p);
        }
    }
}
