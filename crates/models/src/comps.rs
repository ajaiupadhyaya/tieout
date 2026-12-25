//! Trading comparables: what the market pays for similar companies, applied to this one.

use chrono::{Months, NaiveDate};
use tieout_engine::{CellId, Expr, Unit, if_err, if_gt, max, mean, quantile, sum, sum_product};

use crate::company::Work;
use crate::forecast::Plan;
use crate::party::{Figures, Party};

/// One multiple: its key, name, the profit measure under it, and whether the price paid
/// covers the whole enterprise or the shares alone.
pub(crate) struct Metric {
    pub key: &'static str,
    pub name: &'static str,
    under: &'static str,
    of: fn(&Figures) -> Option<f64>,
    whole: bool,
}
pub(crate) const METRICS: [Metric; 4] = [
    Metric { key: "EvRevenue", name: "EV ÷ revenue", under: "Revenue", of: |f| f.revenue, whole: true },
    Metric { key: "EvEbitda", name: "EV ÷ EBITDA", under: "Ebitda", of: |f| f.ebitda, whole: true },
    Metric { key: "EvEbit", name: "EV ÷ operating income", under: "OperatingIncome", of: |f| f.ebit, whole: true },
    Metric { key: "Pe", name: "Price ÷ earnings", under: "NetIncome", of: |f| f.net_income, whole: false },
];
pub(crate) const STATISTICS: [(&str, &str); 6] =
    [("High", "Highest"), ("Upper", "75th percentile"), ("Median", "Median"), ("Mean", "Mean"), ("Lower", "25th percentile"), ("Low", "Lowest")];

pub fn name_of(under: &str) -> &'static str {
    match under {
        "Revenue" => "Revenue",
        "Ebitda" => "EBITDA",
        "OperatingIncome" => "Operating income",
        _ => "Net income",
    }
}

/// How a business runs, beside what is paid for it.
pub(crate) const STATS: [(&str, &str, Unit, &str); 7] = [
    ("GrowthPast", "Revenue growth, last full year", Unit::Percent, ""),
    ("MarginAhead", "EBITDA margin, year ahead", Unit::Percent, "from Tieout's own forecast"),
    ("EbitMargin", "Operating margin, LTM", Unit::Percent, ""),
    ("NetMargin", "Net margin, LTM", Unit::Percent, ""),
    ("ReturnOnBook", "Return on equity, LTM", Unit::Percent, "net income over the latest shareholders' equity; an error when equity is negative"),
    ("DebtToEbitda", "Debt ÷ EBITDA", Unit::Multiple, "last twelve months"),
    ("NetDebtToEbitda", "Net debt ÷ EBITDA", Unit::Multiple, "debt less cash and investments, last twelve months"),
];

fn at_balance(p: &Party) -> String {
    format!("at {}", p.balance_date.format("%-d %b %Y"))
}

impl Work<'_> {
    /// How many forecast years end by the fiscal year end nearest to the price date: none
    /// or one. Deals close there, and "the year ahead" is the one after it.
    pub fn closing(&self) -> usize {
        let end = self.s.column(self.s.last_annual()).end;
        ((self.price_date - end).num_days() as f64 / 365.0).round().clamp(0.0, 1.0) as usize
    }
    pub fn year_end_after(&self, years: usize) -> NaiveDate {
        self.s.column(self.s.last_annual()).end + Months::new(12 * years as u32)
    }

    /// A figure about another company, once however often it is used.
    pub fn about(&mut self, p: &Party, key: &str, year: Option<&str>, label: &str, unit: Unit, note: &str, v: Option<f64>) -> CellId {
        let period = year.map_or(p.ticker.clone(), |y| format!("{} {y}", p.ticker));
        if let Some(c) = self.find(&format!("Other{key}"), &period) {
            return c;
        }
        let saved = if p.saved { ", saved with the app" } else { "" };
        let key = format!("Other{key}");
        match v {
            Some(v) => self.given(&key, Some(&period), label, unit, &format!("{note}{saved}"), v),
            None => self.input(&key, Some(&period), label, unit, "not found in the filings; type a value", f64::NAN),
        }
    }

    /// Another company's figure for one of its own fiscal years.
    fn fiscal_year(&mut self, p: &Party, i: usize, under: &str, of: fn(&Figures) -> Option<f64>) -> CellId {
        let y = &p.years[i];
        let what = if y.actual { "as filed with SEC" } else { "Tieout's own forecast at default assumptions, not an analyst estimate" };
        let note = format!("{what}; year to {}", y.end.format("%-d %b %Y"));
        self.about(p, under, Some(&y.label), name_of(under), Unit::Money, &note, of(&y.f))
    }

    /// Another company's figure for this company's fiscal year `year`, which ends on `end`.
    pub fn about_year(&mut self, p: &Party, under: &str, of: fn(&Figures) -> Option<f64>, year: &str, end: NaiveDate) -> Expr {
        let (key, period) = (format!("Restated{under}"), format!("{} {year}", p.ticker));
        if let Some(c) = self.find(&key, &period) {
            return c.into();
        }
        let Some((a, b, w)) = p.share_of_years(end) else { return Expr::Num(f64::NAN) };
        let ticker = self.ticker.clone();
        let last = self.fiscal_year(p, b, under, of);
        let label = format!("{}, over {ticker}'s year", name_of(under));
        let (e, note) = if a == b {
            (Expr::from(last), "their fiscal years end together".to_string())
        } else {
            let first = self.fiscal_year(p, a, under, of);
            let part = match self.find("LaterYear", &period) {
                Some(c) => c,
                None => self.given("LaterYear", Some(&period), "Part from its later fiscal year", Unit::Percent, &format!("days of {ticker}'s fiscal year that fall in it, over 365"), w),
            };
            (first * (1.0 - Expr::from(part)) + last * part, format!("two of its fiscal years, by days in {ticker}'s"))
        };
        self.formula(&key, Some(&period), &label, Unit::Money, &note, e).into()
    }

    /// Another company's figure for the last twelve months, from the three that it filed where they are known.
    pub fn twelve_months(&mut self, p: &Party, under: &str, of: fn(&Figures) -> Option<f64>) -> CellId {
        let period = format!("{} LTM", p.ticker);
        if let Some(c) = self.find(&format!("Other{under}"), &period) {
            return c;
        }
        let parts = p.so_far.as_ref().and_then(|x| Some((x, of(&x.now)?, of(&x.then)?, of(&p.ltm)?)));
        let year = p.years.iter().rposition(|y| y.actual).filter(|&i| of(&p.years[i].f).is_some());
        let (Some((x, now, then, _)), Some(year)) = (parts, year) else {
            return self.about(p, under, Some("LTM"), name_of(under), Unit::Money, "last twelve months, as filed with SEC", of(&p.ltm));
        };
        let year = self.fiscal_year(p, year, under, of);
        let now = self.about(p, under, Some(&x.label), name_of(under), Unit::Money, "this year so far, as filed with SEC", Some(now));
        let then = self.about(p, under, Some(&x.before), name_of(under), Unit::Money, "the same months a year earlier, as filed with SEC", Some(then));
        self.formula(&format!("Other{under}"), Some(&period), name_of(under), Unit::Money, "last full year, plus this year to date, less the same months a year earlier", year + now - then)
    }

    pub fn debt_of(&mut self, p: &Party) -> CellId {
        self.about(p, "Debt", None, "Debt", Unit::Money, &at_balance(p), p.debt)
    }
    pub fn book_of(&mut self, p: &Party) -> CellId {
        self.about(p, "Book", None, "Shareholders' equity", Unit::Money, &at_balance(p), p.book_equity)
    }

    /// Another company's shares at a price: outstanding, unvested, and options by the treasury stock method.
    pub fn shares_of(&mut self, p: &Party, price: CellId) -> Expr {
        let filed = "from the last annual report";
        let mut count = vec![Expr::from(self.about(p, "Shares", None, "Shares outstanding", Unit::Shares, "as filed with SEC, restated for splits", p.basic))];
        if let Some(n) = p.unvested {
            count.push(self.about(p, "Unvested", None, "Unvested awards", Unit::Shares, filed, Some(n)).into());
        }
        if let Some((n, strike)) = p.options {
            let n = self.about(p, "Options", None, "Options outstanding", Unit::Shares, filed, Some(n));
            let strike = self.about(p, "Strike", None, "Average strike of options", Unit::PerShare, filed, Some(strike));
            count.push(n * max(1.0 - strike / price, 0.0));
        }
        sum(count)
    }

    /// What the market pays for another company: its shares, and with what lenders and others have in it.
    pub fn market_value(&mut self, p: &Party) -> (CellId, CellId) {
        if let (Some(a), Some(b)) = (self.find("PeerCap", &p.ticker), self.find("PeerEv", &p.ticker)) {
            return (a, b);
        }
        let when = p.price_date.format("%-d %b %Y");
        let t = Some(p.ticker.as_str());
        let price = self.about(p, "Price", None, "Share price", Unit::PerShare, &format!("Yahoo Finance, {when}"), p.price);
        let count = self.shares_of(p, price);
        let count = self.formula("PeerDiluted", t, "Diluted shares", Unit::Shares, "outstanding, unvested awards and in-the-money options by the treasury stock method: their holders pay the strike, and that buys back shares at the price", count);
        let cap = self.formula("PeerCap", t, "Market value", Unit::Money, "", price * count);
        // Where the debt is not filed, typing it once is enough for the whole company.
        let claims = match p.preferred.zip(p.outside).filter(|_| p.cash.is_some()) {
            Some((preferred, outside)) => {
                let debt = self.debt_of(p);
                let preferred = self.about(p, "Preferred", None, "Preferred stock", Unit::Money, &at_balance(p), Some(preferred));
                let outside = self.about(p, "Outside", None, "Outside owners", Unit::Money, "of parts of its subsidiaries: their share of profit applied to the market value, or book value if higher", Some(outside));
                let cash = self.about(p, "Cash", None, "Cash & investments", Unit::Money, &at_balance(p), p.cash);
                sum([debt, preferred, outside].map(Expr::from)) - cash
            }
            None => self.about(p, "Claims", None, "Net debt and other claims", Unit::Money, &format!("debt, preferred stock and minorities, less cash and investments, {}", at_balance(p)), p.claims).into(),
        };
        (cap, self.formula("PeerEv", t, "Enterprise value", Unit::Money, "", cap + claims))
    }

    pub fn comparables(&mut self, peers: &[Party], plan: &Plan) {
        let k = self.closing();
        let ahead = plan.labels[k].clone();
        let before = if k == 0 { self.label(self.s.last_annual()) } else { plan.labels[k - 1].clone() };
        let (end, end_before) = (self.year_end_after(k + 1), self.year_end_after(k));
        let ticker = self.ticker.clone();

        // This company, measured the same way.
        let (cap, ev) = (self.cells["MarketCap"], self.cells["MarketEnterprise"]);
        let multiple = |over: CellId, under: Expr| if_gt(under.clone(), 0.0, over / under, f64::NAN);
        for m in &METRICS {
            for (suffix, year) in [("", "LTM"), ("Ahead", ahead.as_str())] {
                if let Some(u) = self.find(m.under, year) {
                    let over = if m.whole { ev } else { cap };
                    self.formula(&format!("Own{}{suffix}", m.key), None, &format!("{ticker}'s {}, {year}", m.name), Unit::Multiple, "", multiple(over, u.into()));
                }
            }
        }
        if let (Some(a), Some(b)) = (self.find("Revenue", &ahead), self.find("Revenue", &before)) {
            self.formula("OwnGrowth", None, &format!("{ticker}'s revenue growth, {ahead}"), Unit::Percent, "", a / b - 1.0);
        }
        if let (Some(a), Some(b)) = (self.find("Ebitda", "LTM"), self.find("Revenue", "LTM")) {
            self.formula("OwnMargin", None, &format!("{ticker}'s EBITDA margin, LTM"), Unit::Percent, "", a / b);
        }
        let own = |w: &Self, key: &str, year: &str| w.find(key, year).map_or(Expr::Num(f64::NAN), Expr::from);
        let last = self.label(self.s.last_annual());
        let bs = self.label(self.balance);
        let positive = |over: Expr, under: Expr| if_gt(under.clone(), 0.0, over / under, f64::NAN);
        let (revenue, ebitda, owed) = (own(self, "Revenue", "LTM"), own(self, "Ebitda", "LTM"), Expr::from(self.cells["Debt"]));
        let own_stats = [
            own(self, "Growth", &last),
            own(self, "Ebitda", &ahead) / own(self, "Revenue", &ahead),
            own(self, "OperatingIncome", "LTM") / revenue.clone(),
            own(self, "NetIncome", "LTM") / revenue,
            positive(own(self, "NetIncome", "LTM"), self.opening(tieout_data::Line::ParentEquity, &bs).map_or(Expr::Num(f64::NAN), Expr::from)),
            positive(owed.clone(), ebitda.clone()),
            positive(owed - self.cells["BridgeAssets"], ebitda),
        ];
        for ((key, name, unit, note), e) in STATS.into_iter().zip(own_stats) {
            self.formula(&format!("Own{key}"), None, &format!("{ticker}'s {name}"), unit, note, e);
        }
        let (tax, gearing) = (self.cells["MarginalTax"], self.cells["DebtToEquity"]);
        let without = |beta: CellId, gearing: CellId| beta / (1.0 + (1.0 - Expr::from(tax)) * gearing);
        if let Some(b) = self.cells.get("RegressionBeta").copied() {
            self.formula("OwnUnlevered", None, &format!("{ticker}'s beta without its debt"), Unit::Number, "", without(b, gearing));
        }
        if peers.is_empty() {
            return;
        }

        // Each statistic reads a run of neighbouring cells, so go measure by measure.
        let values: Vec<(CellId, CellId)> = peers.iter().map(|p| self.market_value(p)).collect();
        let growth: Vec<Expr> = peers
            .iter()
            .map(|p| self.about_year(p, "Revenue", |f| f.revenue, &ahead, end) / self.about_year(p, "Revenue", |f| f.revenue, &before, end_before) - 1.0)
            .collect();
        let margin: Vec<Expr> = peers
            .iter()
            .map(|p| self.twelve_months(p, "Ebitda", |f| f.ebitda) / self.twelve_months(p, "Revenue", |f| f.revenue))
            .collect();
        let row = |w: &mut Self, key: &str, name: &str, unit, note: &str, e: Vec<Expr>| -> Vec<CellId> {
            let cells: Vec<CellId> = peers.iter().zip(e).map(|(p, e)| w.formula(&format!("Peer{key}"), Some(&p.ticker), name, unit, note, e)).collect();
            w.statistics(key, name, unit, &cells);
            cells
        };
        let growth = row(self, "Growth", &format!("Revenue growth, {ahead}"), Unit::Percent, &format!("restated to {ticker}'s fiscal year; from Tieout's own forecasts"), growth);
        row(self, "Margin", "EBITDA margin, LTM", Unit::Percent, "", margin);

        // How each of them runs.
        let mut stats: Vec<Vec<Expr>> = vec![vec![]; STATS.len()];
        for p in peers {
            let revenue = self.twelve_months(p, "Revenue", |f| f.revenue);
            let ebitda = Expr::from(self.twelve_months(p, "Ebitda", |f| f.ebitda));
            let income = self.twelve_months(p, "NetIncome", |f| f.net_income);
            let ebit = self.twelve_months(p, "OperatingIncome", |f| f.ebit);
            let filed = p.years.iter().rposition(|y| y.actual).filter(|&i| i > 0);
            let grown = filed.map_or(Expr::Num(f64::NAN), |i| self.fiscal_year(p, i, "Revenue", |f| f.revenue) / self.fiscal_year(p, i - 1, "Revenue", |f| f.revenue) - 1.0);
            let next = self.about_year(p, "Ebitda", |f| f.ebitda, &ahead, end) / self.about_year(p, "Revenue", |f| f.revenue, &ahead, end);
            let (debt, book) = (self.debt_of(p), self.book_of(p));
            let cash = self.about(p, "Cash", None, "Cash & investments", Unit::Money, &at_balance(p), p.cash);
            let all = [grown, next, ebit / revenue, income / revenue, positive(income.into(), book.into()), positive(debt.into(), ebitda.clone()), positive(debt - cash, ebitda)];
            stats.iter_mut().zip(all).for_each(|(s, e)| s.push(e));
        }
        for ((key, name, unit, note), e) in STATS.into_iter().zip(stats) {
            row(self, key, name, unit, note, e);
        }

        // What their share prices say about the risk of the business, with this company's own debt put back.
        let betas: Vec<CellId> = peers.iter().map(|p| self.about(p, "Beta", None, "Beta from share prices", Unit::Number, &format!("Yahoo Finance, five years of weekly prices to {}; moved one third of the way to 1", p.price_date.format("%-d %b %Y")), p.beta)).collect();
        let levers: Vec<CellId> = peers
            .iter()
            .zip(&values)
            .map(|(p, v)| {
                let debt = self.debt_of(p);
                self.formula("PeerDebtToEquity", Some(&p.ticker), "Debt ÷ equity, at market", Unit::Percent, "", debt / v.0)
            })
            .collect();
        let bare = betas.iter().zip(&levers).map(|(&b, &l)| without(b, l)).collect();
        row(self, "Unlevered", "Beta without debt", Unit::Number, "Hamada: beta ÷ (1 + (1 − tax) × debt ÷ equity)", bare);
        let middle = self.cells["StatMedian.Unlevered"];
        let beta = self.formula("PeersBeta", None, "Peers' beta, at this leverage", Unit::Number, "the median without debt × (1 + (1 − tax) × debt ÷ equity)", middle * (1.0 + (1.0 - Expr::from(tax)) * gearing));
        let ke = self.formula("PeersCostOfEquity", None, "Cost of equity on it", Unit::Percent, "", self.cells["RiskFree"] + beta * self.cells["EquityPremium"]);
        let share = self.cells["EquityShare"];
        let rate = share * ke + (1.0 - Expr::from(share)) * self.cells["CostOfDebt"] * (1.0 - Expr::from(tax)) + self.cells["WaccShift"];
        self.formula("PeersWacc", None, "Cost of capital on it", Unit::Percent, "a second opinion; the valuation uses the one above", rate);

        let claims = ev - cap;
        let shares = self.cells["SharesNow"];
        let mut against = vec![];
        for (suffix, year) in [("", "LTM"), ("Ahead", ahead.as_str())] {
            for m in &METRICS {
                let under: Vec<Expr> = peers
                    .iter()
                    .map(|p| match suffix {
                        "" => self.twelve_months(p, m.under, m.of).into(),
                        _ => self.about_year(p, m.under, m.of, &ahead, end),
                    })
                    .collect();
                let e = under.into_iter().zip(&values).map(|(u, v)| multiple(if m.whole { v.1 } else { v.0 }, u)).collect();
                let key = format!("{}{suffix}", m.key);
                let note = if suffix.is_empty() { "last twelve months; an error when the figure below is not positive".to_string() } else { format!("on Tieout's own forecast, restated to {ticker}'s fiscal year") };
                let cells = row(self, &key, &format!("{}, {year}", m.name), Unit::Multiple, &note, e);
                if key == "EvEbitdaAhead" {
                    against = cells;
                }
                let Some(own) = self.find(m.under, year) else { continue };
                for (kind, stat, which) in [("Low", "Lower", "25th percentile"), ("Mid", "Median", "median"), ("High", "Upper", "75th percentile")] {
                    let x = self.cells[&format!("Stat{stat}.{key}")];
                    let equity = if m.whole { x * own - claims.clone() } else { x * own };
                    self.formula(&format!("Comps{kind}.{key}"), None, &format!("Value at the {which} {}, {year}", m.name), Unit::PerShare, "over the shares the market value is counted on, so the company's own multiple gives its own price", equity / shares);
                }
            }
        }

        // The multiple against growth, by least squares over the peers that have both.
        let (Some(own), Some(profit)) = (self.cells.get("OwnGrowth").copied(), self.find("Ebitda", &ahead)) else { return };
        let pairs: Vec<(CellId, CellId)> = growth.into_iter().zip(against).collect();
        // One line for each step, with a cell for each peer. A peer without both counts for nothing.
        let each = |w: &mut Self, key: &str, label: &str, unit, f: &dyn Fn(usize) -> Expr| -> Vec<CellId> {
            peers.iter().enumerate().map(|(i, p)| w.formula(key, Some(&p.ticker), label, unit, "", f(i))).collect()
        };
        let both = each(self, "FitHas", "Has growth and a multiple", Unit::Number, &|i| if_err((pairs[i].0 + pairs[i].1) * 0.0 + 1.0, 0.0));
        let xs = each(self, "FitX", "Growth, if both", Unit::Percent, &|i| if_err(pairs[i].0 * both[i], 0.0));
        let ys = each(self, "FitY", "Multiple, if both", Unit::Multiple, &|i| if_err(pairs[i].1 * both[i], 0.0));
        let add = |v: &[CellId]| sum(v.iter().map(|&c| Expr::from(c)));
        let n = self.formula("FitCount", None, "Peers with both figures", Unit::Number, "", add(&both));
        let enough = |e: Expr| if_gt(n, 2.0, e, f64::NAN);
        let mx = self.formula("FitMeanGrowth", None, "Their mean growth", Unit::Percent, "", add(&xs) / n);
        let my = self.formula("FitMeanMultiple", None, "Their mean multiple", Unit::Multiple, "", add(&ys) / n);
        let dx = each(self, "FitGrowthGap", "Growth, from the mean", Unit::Percent, &|i| (xs[i] - mx) * both[i]);
        let dy = each(self, "FitMultipleGap", "Multiple, from the mean", Unit::Multiple, &|i| (ys[i] - my) * both[i]);
        let product = |a: &[CellId], b: &[CellId]| sum_product(a.iter().copied(), b.iter().copied());
        let sxx = self.formula("FitSxx", None, "Spread of growth", Unit::Number, "sum of squared distances from the mean", product(&dx, &dx));
        let syy = self.formula("FitSyy", None, "Spread of multiples", Unit::Number, "sum of squared distances from the mean", product(&dy, &dy));
        let sxy = self.formula("FitSxy", None, "Growth and multiple together", Unit::Number, "sum of the products of the two distances", product(&dx, &dy));
        let slope = self.formula("FitSlope", None, "Multiple per unit of growth", Unit::Number, "least squares; needs at least three peers", enough(sxy / sxx));
        let start = self.formula("FitIntercept", None, "Multiple at no growth", Unit::Multiple, "", my - slope * mx);
        self.formula("FitR2", None, "Share of variation explained", Unit::Percent, "R²; with this few peers even a high figure is weak evidence", enough(sxy * sxy / (sxx * syy)));
        let x = self.formula("FitMultiple", None, &format!("Multiple the line gives {ticker}"), Unit::Multiple, "", start + slope * own);
        self.formula("FitValue", None, "Value per share on the line", Unit::PerShare, "", (x * profit - claims) / shares);
    }

    fn statistics(&mut self, key: &str, name: &str, unit: Unit, of: &[CellId]) {
        for (stat, title) in STATISTICS {
            let e = match stat {
                "High" => quantile(1.0, of.iter().copied()),
                "Upper" => quantile(0.75, of.iter().copied()),
                "Median" => quantile(0.5, of.iter().copied()),
                "Lower" => quantile(0.25, of.iter().copied()),
                "Low" => quantile(0.0, of.iter().copied()),
                _ => mean(of.iter().copied()),
            };
            self.formula(&format!("Stat{stat}.{key}"), None, &format!("{title} {name}"), unit, "of the peers for which it can be calculated", e);
        }
    }
}
