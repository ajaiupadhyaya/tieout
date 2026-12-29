//! Real options: what it is worth to be able to expand, to sell up, or to wait,
//! when nobody knows how the business will do.
//!
//! The lattice is Cox, Ross and Rubinstein (1979). The value of the business and what it
//! throws off come from the cash flow model.

use tieout_data::Line;
use tieout_engine::{CellId, Expr, State, Unit};

use crate::capital::{Capital, GAP};
use crate::company::{CompanyModel, Work, dated};

/// A value that moves at random until some date. Rates are continuous.
#[derive(Clone, Copy, Debug)]
pub struct Lattice {
    pub value: f64,
    pub rate: f64,
    /// Cash it throws off each year, as a share of its value.
    pub payout: f64,
    pub volatility: f64,
    pub years: f64,
    pub steps: usize,
}

#[derive(Clone, Debug)]
pub struct Priced {
    pub value: f64,
    /// Whether to use it at once.
    pub now: bool,
    /// At each step: the time, and the values at or below which and at or above which to
    /// use it. NaN where there is none.
    pub edges: Vec<(f64, f64, f64)>,
}

impl Lattice {
    /// What the right to receive `gain(value)` is worth: at any time, or only at the end.
    pub fn price(&self, early: bool, gain: impl Fn(f64) -> f64) -> Priced {
        let n = self.steps.max(1);
        let dt = self.years / n as f64;
        let up = (self.volatility * dt.sqrt()).exp();
        let p = (((self.rate - self.payout) * dt).exp() - 1.0 / up) / (up - 1.0 / up);
        let sound = self.value > 0.0 && self.years > 0.0 && self.volatility > 0.0 && (0.0..=1.0).contains(&p);
        if !sound {
            return Priced { value: f64::NAN, now: false, edges: vec![] };
        }
        let later = (-self.rate * dt).exp();
        // Every value the lattice can take, two to a rise, so that none is computed twice.
        let worth: Vec<f64> = (0..=2 * n).map(|k| self.value * (self.volatility * dt.sqrt() * (k as f64 - n as f64)).exp()).collect();
        let gains: Vec<f64> = worth.iter().map(|&v| gain(v).max(0.0)).collect();
        let mut held: Vec<f64> = (0..=n).map(|j| gains[2 * j]).collect();
        let mut edges = vec![(self.years, f64::NAN, f64::NAN); n + 1];
        let mut now = false;
        for i in (0..=n).rev() {
            let node = |j: usize| n - i + 2 * j;
            let mut used = vec![false; i + 1];
            for j in 0..=i {
                let g = gains[node(j)];
                if i < n {
                    held[j] = later * (p * held[j + 1] + (1.0 - p) * held[j]);
                }
                used[j] = g > 0.0 && (i == n || early && g >= held[j]);
                if used[j] {
                    held[j] = g;
                }
            }
            let low = used.iter().take_while(|u| **u).count();
            let high = used.iter().rev().take_while(|u| **u).count();
            // When every node is used, one side alone explains it: the one that gains more at its end.
            let all = low == i + 1;
            let rises = gains[node(i)] >= gains[node(0)];
            edges[i] = (
                i as f64 * dt,
                if low > 0 && !(all && rises) { worth[node(low - 1)] } else { f64::NAN },
                if high > 0 && !(all && !rises) { worth[node(i + 1 - high)] } else { f64::NAN },
            );
            now = i == 0 && used[0];
        }
        Priced { value: held[0], now, edges }
    }
}

/// One choice the owners have.
#[derive(Clone, Debug)]
pub struct Choice {
    pub label: &'static str,
    /// What having the choice adds, in dollars.
    pub value: f64,
    pub per_share: f64,
    pub now: bool,
    pub edges: Vec<(f64, f64, f64)>,
}

/// The choices, priced together.
#[derive(Clone, Debug)]
pub struct Choices {
    /// The business as the cash flow model values it.
    pub business: f64,
    pub years: f64,
    pub expand: Choice,
    pub abandon: Choice,
    /// Having both, of which only one can be used.
    pub both: Choice,
    /// The right to a new project, whenever it is started.
    pub project: Choice,
    /// Value of the project started today, less its cost.
    pub start_now: f64,
    /// What it adds to be able to wait.
    pub waiting: f64,
}

/// Steps in the lattice. At 500 a value is within about 0.1% of the limit.
pub const STEPS: usize = 500;

impl Work<'_> {
    pub fn options(&mut self, cap: &Capital, labels: &[String]) {
        use Unit::*;
        let m = self.market;
        let quote = m.quote.as_ref();
        let moved = self.observed(
            "ShareVolatility", "Share price volatility, a year", Percent, quote.and_then(|q| q.value.volatility),
            quote.filter(|q| q.value.volatility.is_some()).map_or(GAP.into(), |q| format!("daily moves over the past year, {}", dated(&q.source, q.as_of, q.stale))),
        );
        let share = self.cells["EquityShare"];
        self.formula("OptionVolatility", None, "Volatility of the business", Percent, "the shares' own × equity's share of capital, as debt hardly moves", moved * share);
        self.input("OptionYears", None, "Years to decide", Number, "default: five, a judgement", 5.0);
        let rate = m.curve.as_ref().map(|c| c.value.at(5.0));
        self.observed("OptionRate", "Risk-free rate over that time", Percent, rate, m.curve.as_ref().map_or(GAP.into(), |c| format!("5-year yield, {}", dated(&c.source, c.as_of, c.stale))));
        let next = &labels[1];
        let business = self.cells["EnterpriseValue"];
        let flow = self.find("FreeCashFlow", next).expect("the plan has free cash flow");
        self.formula("OptionPayout", None, "Cash it throws off a year", Percent, &format!("free cash flow in {next} ÷ enterprise value"), flow / business);

        let part = self.input("ExpandShare", None, "Expansion, share of the business", Percent, "default: a fifth larger, an example", 0.20);
        let price = self.input("ExpandPrice", None, "Cost ÷ value it adds today", Percent, "default: costs what it is worth, so expanding today gains nothing", 1.0);
        self.formula("ExpandCost", None, "Cost of expanding", Money, "fixed at today's figure", business * part * price);

        // Berger, Ofek and Swary (1996) measured what a dollar of book value fetched when businesses closed.
        let bs = self.label(self.balance);
        let mut sale: Vec<Expr> = vec![];
        for (line, key, label, fetched) in [
            (Line::Receivables, "SellReceivables", "Receivables fetch", 0.72),
            (Line::Inventory, "SellInventory", "Inventories fetch", 0.55),
            (Line::Ppe, "SellFixed", "Plant and equipment fetch", 0.54),
        ] {
            if let Some(book) = self.opening(line, &bs) {
                let r = self.input(key, None, label, Percent, "of book value; default: the average over closed businesses, Berger, Ofek and Swary (1996)", fetched);
                sale.push(book * r);
            }
        }
        let owed = self.line(Line::Payables, &bs).or_else(|| self.line(Line::Payables, &self.label(self.s.last_annual())));
        let owed = match owed {
            Some(c) => {
                self.formula("SupplierClaim", None, "Trade payable claim", Money, "latest separate supplier balance, annual if interim accruals are bundled", c)
            }
            None => self.input(
                "SupplierClaim",
                None,
                "Trade payable claim",
                Money,
                "separate trade balance unavailable. Enter the supplier claim to enable abandonment",
                f64::NAN,
            ),
        };
        self.formula("SaleValue", None, "What closing it would raise", Money, "after paying suppliers", tieout_engine::sum(sale) - owed);

        let spend = self.find(Line::Capex.key(), next).expect("the plan has capital expenditure");
        let cost = self.formula("ProjectCost", None, "Cost of the project", Money, &format!("as an example: all capital expenditure planned for {next}"), 0.0 - Expr::from(spend));
        let earned = self.cells.get("ReturnOnNew").and_then(|&c| self.number(c)).unwrap_or(f64::NAN);
        let earned = self.input("ProjectReturn", None, "Its yearly return on cost, after tax", Percent, "default: the return on new investment from the Value screen", earned);
        self.formula("ProjectValue", None, "Its value if started today", Money, "the yearly return for ever, at the cost of capital", cost * earned / cap.wacc);
        self.formula("ProjectPayout", None, "Profit missed by waiting a year", Percent, "the yearly return ÷ the value, which is the cost of capital", cap.wacc);
    }
}

impl CompanyModel {
    /// The value of flexibility. `None` for a model without it, such as a bank's.
    pub fn options(&self, s: &State) -> Option<Choices> {
        let get = |k: &str| self.model.find(k).map_or(f64::NAN, |c: CellId| self.model.get(s, c));
        self.model.find("OptionVolatility")?;
        let continuous = |r: f64| r.ln_1p();
        let business = get("EnterpriseValue");
        let base = Lattice {
            value: business,
            rate: continuous(get("OptionRate")),
            payout: continuous(get("OptionPayout")),
            volatility: get("OptionVolatility"),
            years: get("OptionYears"),
            steps: STEPS,
        };
        let shares = get("DilutedCount");
        let choice = |label, p: Priced| Choice { label, value: p.value, per_share: p.value / shares, now: p.now, edges: p.edges };
        let (part, cost, sale) = (get("ExpandShare"), get("ExpandCost"), get("SaleValue"));
        // `f64::max` would turn a missing figure into nothing.
        let known = |x: f64, l: &Lattice| if x.is_nan() { Lattice { value: f64::NAN, ..*l } } else { *l };
        let grow = move |v: f64| part * v - cost;
        let close = move |v: f64| sale - v;
        let (price, worth) = (get("ProjectCost"), get("ProjectValue"));
        let plan = known(price, &Lattice { value: worth, payout: continuous(get("ProjectPayout")), ..base });
        let project = choice("New project", plan.price(true, |v| v - price));
        let start_now = worth - price;
        Some(Choices {
            business,
            years: base.years,
            expand: choice("Expand", known(part + cost, &base).price(true, grow)),
            abandon: choice("Close", known(sale, &base).price(true, close)),
            both: choice("Either", known(part + cost + sale, &base).price(true, |v| grow(v).max(close(v)))),
            waiting: project.value - start_now.max(0.0),
            project,
            start_now,
        })
    }
}
