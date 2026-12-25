//! Banks. Deposits and borrowing are a bank's raw material rather than its financing, so
//! there is no enterprise value or free cash flow. What is worth something is equity:
//! its book value, plus what it earns beyond the return shareholders ask for.

use tieout_data::Line;
use tieout_engine::{CellId, Expr, Unit, if_gt, pow, sum};

use crate::capital::{GAP, Traded};
use crate::company::{Keys, Options, Work, dated};
use crate::dcf::{discount, terminal_value};
use crate::rest::Rest;

/// Profit beyond what shareholders ask for the use of `open` over `years`.
pub fn excess_income(income: impl Into<Expr>, open: impl Into<Expr>, rate: impl Into<Expr>, years: impl Into<Expr>) -> Expr {
    income.into() - open.into() * (pow(1.0 + rate.into(), years) - 1.0)
}

pub(crate) struct BankCapital {
    pub market: Traded,
    pub cost_of_equity: CellId,
    /// The cost of equity with the user's own adjustment.
    pub rate: CellId,
    pub shift: CellId,
}

pub(crate) struct BankPlan {
    pub labels: Vec<String>,
    growth_shift: CellId,
    margin_shift: CellId,
    terminal_growth: CellId,
    opening: CellId,
    tangible: CellId,
    /// The first year in its two parts, if some of it is reported.
    pub rest: Option<Rest>,
}

const PACE: &str = "default: this year so far as it is, and the average for the rest";

impl Work<'_> {
    pub fn bank_capital(&mut self) -> BankCapital {
        use Unit::*;
        let m = self.market;
        let market = self.traded();
        let industry = self.observed(
            "IndustryBeta", "Industry beta, as traded", Number, m.industry.as_ref().map(|i| i.value.levered_beta),
            m.industry.as_ref().map_or(GAP.into(), |i| format!("{}, {} firms, {}; banks' debt is their business, so it is not taken out", i.value.name, i.value.firms, dated(&i.source, i.as_of, i.stale))),
        );
        let beta = match market.regression {
            Some(r) => {
                let weight = self.input("BetaWeight", None, "Weight on industry beta", Percent, "default: half; small banks that rarely trade pull the industry's average down", 0.5);
                self.formula("Beta", None, "Beta", Number, "", weight * industry + (1.0 - Expr::from(weight)) * r)
            }
            None => self.formula("Beta", None, "Beta", Number, "industry only; no price history for a regression", industry),
        };
        let cost_of_equity = self.formula("CostOfEquity", None, "Cost of equity", Percent, "capital asset pricing model", market.risk_free + beta * market.premium);
        self.five_factors(market.risk_free);
        let shift = self.input("WaccShift", None, "Discount rate adjustment", Percent, "your own addition to the computed rate", 0.0);
        let rate = self.formula("EquityRate", None, "Cost of equity used", Percent, "", cost_of_equity + shift);
        BankCapital { market, cost_of_equity, rate, shift }
    }

    /// Yearly measures of a bank, for actual and forecast years alike.
    pub fn bank_ratios(&mut self, p: &str, before: Option<&str>) {
        use Unit::*;
        let at = |w: &Self, l: Line| w.line(l, p);
        let old = |w: &Self, k: &str| before.and_then(|b| w.find(k, b));
        if self.find("CommonEquity", p).is_none()
            && let (Some(all), Some(pref)) = (at(self, Line::ParentEquity), at(self, Line::PreferredEquity))
        {
            self.formula("CommonEquity", Some(p), "Common equity", Money, "shareholders' equity less preferred stock", all - pref);
        }
        if self.find("CommonIncome", p).is_none()
            && let (Some(all), Some(pref)) = (at(self, Line::NetIncome), at(self, Line::PreferredDividends))
        {
            self.formula("CommonIncome", Some(p), "Net income to common", Money, "", all - pref);
        }
        let average = |w: &Self, l: Line| Some((w.line(l, p)? + Expr::from(w.line(l, before?)?)) / 2.0);
        let assets = average(self, Line::TotalAssets);
        // In forecast years these are the assumptions, and the amounts follow from them.
        if self.find("GrowthRate", p).is_none() {
            if let (Some(now), Some(then)) = (at(self, Line::TotalAssets), old(self, "TotalAssets")) {
                self.formula("GrowthRate", Some(p), "Asset growth", Percent, "", now / then - 1.0);
            }
            if let Some(a) = &assets {
                for (l, key, label) in [(Line::NetInterestIncome, "NetInterestRate", "Net interest ÷ average assets"), (Line::Fees, "FeeRate", "Fees & other ÷ average assets")] {
                    if let Some(x) = at(self, l) {
                        self.formula(key, Some(p), label, Percent, "", x / a.clone());
                    }
                }
            }
            if let (Some(c), Some(r)) = (at(self, Line::BankCosts), at(self, Line::Revenue)) {
                self.formula("CostRatio", Some(p), "Costs ÷ revenue", Percent, "the efficiency ratio; lower is better", c / r);
            }
            if let (Some(x), Some(base)) = (at(self, Line::Provision), average(self, self.provision_base())) {
                self.formula("ProvisionRate", Some(p), self.provision_label(), Percent, "", x / base);
            }
            if let (Some(t), Some(pre)) = (at(self, Line::IncomeTax), at(self, Line::PretaxIncome)) {
                self.formula("TaxRate", Some(p), "Tax rate", Percent, "", if_gt(pre, 0.0, t / pre, f64::NAN));
            }
        }
        if let (Some(r), Some(b)) = (at(self, Line::Revenue), old(self, "Revenue")) {
            self.formula("Growth", Some(p), "Revenue growth", Percent, "", r / b - 1.0);
        }
        if let (Some(ni), Some(a)) = (at(self, Line::NetIncome), assets) {
            self.formula("ReturnOnAssets", Some(p), "Return on average assets", Percent, "", ni / a);
        }
        // The forecast keeps goodwill as it is, without a line for each year.
        let held = |w: &Self, p: &str| match w.cells.get("OpeningIntangibles") {
            Some(&c) if w.line(Line::Goodwill, p).is_none() => c.into(),
            _ => w.or_zero(Line::Goodwill, p) + w.or_zero(Line::Intangibles, p),
        };
        if let (Some(ni), Some(e)) = (self.find("CommonIncome", p), old(self, "CommonEquity")) {
            self.formula("ReturnOnEquity", Some(p), "Return on common equity", Percent, "on equity at the start of the year; an error when that is negative", if_gt(e, 0.0, ni / e, f64::NAN));
            let t = e - held(self, before.unwrap());
            self.formula("ReturnOnTangible", Some(p), "Return on tangible equity", Percent, "leaves goodwill and intangibles out of equity", if_gt(t.clone(), 0.0, ni / t, f64::NAN));
        }
        if let (Some(e), Some(a)) = (self.find("CommonEquity", p), at(self, Line::TotalAssets)) {
            let h = held(self, p);
            self.formula("TangibleRatio", Some(p), "Tangible equity ÷ tangible assets", Percent, "common equity less goodwill and intangibles, over assets less the same", (e - h.clone()) / (a - h));
        }
        if let (Some(l), Some(d)) = (at(self, Line::Loans), at(self, Line::Deposits)) {
            self.formula("LoansToDeposits", Some(p), "Loans ÷ deposits", Percent, "", l / d);
        }
    }

    /// Losses come from loans; where a bank does not give a total for them, all assets stand in.
    fn provision_base(&self) -> Line {
        let there = |c| self.past(Line::Loans, c).is_some();
        if there(self.s.last_annual()) && self.recent(3).into_iter().all(there) { Line::Loans } else { Line::TotalAssets }
    }
    fn provision_label(&self) -> &'static str {
        if self.provision_base() == Line::Loans { "Provision ÷ average loans" } else { "Provision ÷ average assets" }
    }

    pub fn bank_forecast(&mut self, o: &Options) -> BankPlan {
        use Unit::*;
        let last_col = self.s.last_annual();
        let last = self.label(last_col);
        let bs = self.label(self.balance);
        let year_end = self.s.column(last_col).end;
        let bs_date = self.s.column(self.balance).end;
        let first_year = self.s.column(last_col).fiscal_year + 1;
        let n = o.years.unwrap_or(5).clamp(3, 15);
        let labels: Vec<String> = (0..n as i32).map(|i| format!("FY{:02}E", (first_year + i).rem_euclid(100))).collect();
        let rf = self.market.curve.as_ref().map(|c| c.value.at(10.0));
        let long_run = rf.map_or(0.025, |r| r.min(0.025)).max(0.0);

        let rest = self.rest_of(&labels[0]);
        if let Some(r) = &rest {
            self.rest_of_last_year(r);
        }

        let terminal_growth = self.input("TerminalGrowth", None, "Terminal growth", Percent, "default: 2.5%, or the risk-free rate if lower", long_run);
        let growth_shift = self.input("GrowthShift", None, "Growth, every year", Percent, "added to asset growth in every forecast year; what is already reported does not move", 0.0);
        let margin_shift = self.input("MarginShift", None, "Margin, every year", Percent, "taken off costs ÷ revenue in every forecast year; what is already reported does not move", 0.0);

        // Equity to start from.
        let paid = self.past(Line::PreferredDividends, last_col).unwrap_or(0.0);
        let preferred = match self.opening(Line::PreferredEquity, &bs) {
            Some(c) => self.formula("PreferredBook", None, "Preferred stock", Money, "belongs to its own holders, not to the shares", c),
            None if paid == 0.0 => self.input("PreferredBook", None, "Preferred stock", Money, "none reported, and no preferred dividends", 0.0),
            None => {
                self.warnings.push("Its filings give no usable figure for preferred stock. Type it on the Value screen to finish the valuation.".into());
                self.input("PreferredBook", None, "Preferred stock", Money, "not reported in a usable form; type a value", f64::NAN)
            }
        };
        let or_zero = |w: &Self, l: Line| w.opening(l, &bs).map_or(Expr::Num(0.0), Expr::from);
        let whole = or_zero(self, Line::ParentEquity);
        let opening = self.formula("OpeningCommon", None, "Common equity", Money, &format!("book value, {} balance sheet", bs_date.format("%-d %b %Y")), whole - preferred);
        let goodwill = or_zero(self, Line::Goodwill) + or_zero(self, Line::Intangibles);
        let held = self.formula("OpeningIntangibles", None, "Goodwill & intangibles", Money, "kept as they are", goodwill);
        let tangible = self.formula("OpeningTangible", None, "Tangible common equity", Money, "", opening - held);
        let assets0 = or_zero(self, Line::TotalAssets);
        let capital_shift = self.input("CapitalShift", None, "Capital ratio, change from today", Percent, "default: none; more capital is safer and earns less", 0.0);
        let target = self.formula("CapitalTarget", None, "Tangible equity ÷ tangible assets kept", Percent, "today's own ratio plus the change; profit beyond what this needs is paid out", tangible / (assets0.clone() - held) + capital_shift);

        // Rates, each over the average of the balances at both ends of the year.
        let known = ((bs_date - year_end).num_days() as f64 / 365.0).clamp(0.0, 1.0);
        let ytd = self.s.year_to_date().filter(|c| *c == self.balance && known > 0.0);
        let base = self.provision_base();
        let rate = |w: &Self, l: Line, over: Line, years: usize| -> f64 {
            let v: Vec<f64> = w.recent(years + 1).windows(2).filter_map(|y| Some(w.past(l, y[1])? / ((w.past(over, y[0])? + w.past(over, y[1])?) / 2.0))).filter(|x| x.is_finite()).collect();
            if v.is_empty() { f64::NAN } else { v.iter().sum::<f64>() / v.len() as f64 }
        };
        let pace = |w: &Self, l: Line, over: Line| ytd.and_then(|c| Some(w.past(l, c)? / known / ((w.past(over, last_col)? + w.past(over, c)?) / 2.0))).filter(|x| x.is_finite());
        // Where the reported months are kept apart, the rates are for the months left.
        let blend = |so_far: Option<f64>, average: f64| so_far.filter(|_| rest.is_none()).map_or(average, |x| x * known + average * (1.0 - known));
        let half = known > 0.45;
        let interest_so_far = pace(self, Line::NetInterestIncome, Line::TotalAssets).filter(|_| half);
        let interest_note = if interest_so_far.is_some() { "default: this year's rate so far" } else { "default: last year's rate" };
        let interest = interest_so_far.unwrap_or_else(|| rate(self, Line::NetInterestIncome, Line::TotalAssets, 1));
        let fee = rate(self, Line::Fees, Line::TotalAssets, 3);
        let fee_first = blend(pace(self, Line::Fees, Line::TotalAssets), fee);
        let cost = self.mean_share(Line::BankCosts, Line::Revenue).unwrap_or(f64::NAN);
        let cost_first = blend(ytd.and_then(|c| Some(self.past(Line::BankCosts, c)? / self.past(Line::Revenue, c)?)), cost);
        let loss = rate(self, Line::Provision, base, 10);
        let loss_first = blend(pace(self, Line::Provision, base), loss);
        let tax = {
            let (mut paid, mut profit) = (0.0, 0.0);
            for c in self.recent(3) {
                if let (Some(t), Some(p)) = (self.past(Line::IncomeTax, c), self.past(Line::PretaxIncome, c)) {
                    paid += t;
                    profit += p;
                }
            }
            if profit > 0.0 { (paid / profit).clamp(0.05, 0.35) } else { 0.25 }
        };
        let years = self.recent(4);
        let average = match (self.past(Line::TotalAssets, years[0]), self.past(Line::TotalAssets, last_col)) {
            (Some(a), Some(b)) if years.len() > 1 && a > 0.0 => ((b / a).powf(1.0 / (years.len() - 1) as f64) - 1.0).clamp(-0.05, 0.10),
            _ => long_run,
        };
        let so_far = ytd.filter(|_| half).and_then(|c| Some(self.past(Line::TotalAssets, c)? / self.past(Line::TotalAssets, last_col)? - 1.0));
        let outside = self.mean(|w, c| Some(w.past(Line::MinorityIncome, c)? / w.past(Line::NetIncomeAll, c).filter(|x| *x > 0.0)?)).unwrap_or(0.0).clamp(-0.5, 0.5);
        let outside = self.input("MinorityShare", None, "Outside owners' share of profit", Percent, "default: average of the last three years", outside);
        let preferred_yearly = self.input("PreferredYearly", None, "Preferred dividends, each year", Money, "default: last year's", paid);
        let share = |w: &Self, l: Line, of: Line| w.past(l, w.balance).zip(w.past(of, w.balance)).map(|(a, b)| a / b);
        let loans = if base == Line::Loans { share(self, Line::Loans, Line::TotalAssets).or_else(|| share_at(self, Line::Loans, last_col)) } else { None };
        let loans = loans.map(|x| self.input("LoanShare", None, "Loans ÷ assets", Percent, "default: as on the latest balance sheet", x));
        let deposits = share(self, Line::Deposits, Line::TotalLiabilities).map(|x| self.input("DepositShare", None, "Deposits ÷ liabilities", Percent, "default: as on the latest balance sheet", x));
        let minority = or_zero(self, Line::MinorityEquity) + or_zero(self, Line::TemporaryEquity);
        let has_minority = self.opening(Line::MinorityEquity, &bs).or(self.opening(Line::TemporaryEquity, &bs)).is_some();

        self.timing(&labels);
        let reported = self.line(Line::NetIncome, &bs).filter(|_| ytd.is_some());
        let mut open = last.clone();
        for (i, p) in labels.iter().enumerate() {
            let here = Some(p.as_str());
            let first = i == 0;
            // The first year may be partly reported. Then its income is forecast for the months
            // left, `q`, and its balances open from the latest report.
            let part = rest.as_ref().filter(|_| first);
            let q = part.map_or(p, |r| &r.left).clone();
            let ahead = Some(q.as_str());
            let year_part = self.find("YearPart", p).expect("every forecast year has its timing");
            let span = |e: Expr| if part.is_some() { e * year_part } else { e };
            let from = part.map_or(&open, |r| &r.filed).clone();
            let (g, note) = match so_far {
                Some(_) if part.is_some() => (0.0, "default: none in the months left"),
                Some(x) if first => (x, "default: this year's growth so far, and none in the months left"),
                _ => (average + (long_run - average) * i as f64 / (n - 1) as f64, "default: the three-year average, fading in a straight line to terminal growth"),
            };
            let g = self.input("GrowthRate", here, "Asset growth", Percent, note, g);
            let (growth_shock, margin_shock) = self.shocks(p);
            let before = self.line(Line::TotalAssets, &from).expect("every balance sheet has total assets");
            let mut changes = growth_shift + growth_shock;
            let mut squeeze = margin_shift + margin_shock;
            if ytd.is_some() && rest.is_none() {
                let open = self.given("StillOpen", here, "Share of the year not yet reported", Percent, "by days; changes to growth and margin count for this part only", if first { 1.0 - known } else { 1.0 });
                (changes, squeeze) = (changes * open, squeeze * open);
            }
            let assets = self.formula("TotalAssets", here, "Total assets", Money, if part.is_some() { "from the latest report, growing at a yearly rate for the months left" } else { "" }, before * (1.0 + span(g + changes)));
            let average = |now: CellId, then: CellId| (Expr::from(now) + then) / 2.0;

            // Income.
            let r = self.input("NetInterestRate", here, "Net interest ÷ average assets", Percent, interest_note, interest);
            let nii = self.formula("NetInterestIncome", ahead, "Net interest income", Money, "", span(r * average(assets, before)));
            let first_note = |average: &'static str| if first && ytd.is_some() && part.is_none() { PACE } else { average };
            let r = self.input("FeeRate", here, "Fees & other ÷ average assets", Percent, first_note("default: average of the last three years"), if first { fee_first } else { fee });
            let fees = self.formula("Fees", ahead, Line::Fees.label(), Money, "", span(r * average(assets, before)));
            let revenue = self.formula("Revenue", ahead, "Revenue", Money, "", nii + fees);
            let r = self.input("CostRatio", here, "Costs ÷ revenue", Percent, first_note("default: average of the last three years"), if first { cost_first } else { cost });
            let costs = self.formula("BankCosts", ahead, "Operating costs", Money, "", revenue * (r - squeeze));
            self.formula("OtherCosts", ahead, "Running costs", Money, "no return is so high that there are none", costs);
            let (base_now, base_then) = match loans {
                Some(share) => {
                    let now = self.formula("Loans", here, Line::Loans.label(), Money, "", assets * share);
                    (now, if part.is_some() { self.opening(Line::Loans, &from) } else { self.line(Line::Loans, &from) }.unwrap())
                }
                None => (assets, before),
            };
            let label = self.provision_label();
            let r = self.input("ProvisionRate", here, label, Percent, first_note("default: average of the last ten years, good and bad"), if first { loss_first } else { loss });
            let provision = self.formula("Provision", ahead, Line::Provision.label(), Money, "", span(r * average(base_now, base_then)));
            let pretax = self.formula("PretaxIncome", ahead, "Pre-tax income", Money, "", revenue - costs - provision);
            let r = self.input("TaxRate", here, "Tax rate", Percent, "default: tax paid over profit, last three years", tax);
            let owed = self.formula("IncomeTax", ahead, "Income tax", Money, "a loss is taken to earn its tax back", pretax * r);
            let all = self.formula("NetIncomeAll", ahead, Line::NetIncomeAll.label(), Money, "", pretax - owed);
            let theirs = self.formula("MinorityIncome", ahead, "Minority interest", Money, "", all * outside);
            let net = self.formula("NetIncome", ahead, "Net income", Money, "", all - theirs);
            let pd = self.formula("PreferredDividends", ahead, "Preferred dividends", Money, "", span(preferred_yearly.into()));
            let common = self.formula("CommonIncome", ahead, "Net income to common", Money, "", net - pd);
            let common = match part {
                None => common,
                Some(r) => {
                    let filed = |w: &Self, l: Line| w.line(l, &r.filed).expect("the report was checked for it");
                    for (l, left) in [(Line::NetInterestIncome, nii), (Line::Fees, fees), (Line::Revenue, revenue), (Line::BankCosts, costs), (Line::Provision, provision), (Line::PretaxIncome, pretax), (Line::IncomeTax, owed), (Line::NetIncomeAll, all), (Line::NetIncome, net)] {
                        let done = filed(self, l);
                        self.whole_year(r, l, done, left);
                    }
                    let (whole, own) = (filed(self, Line::NetIncomeAll), filed(self, Line::NetIncome));
                    self.whole_year(r, Line::MinorityIncome, whole - own, theirs);
                    let already = self.or_zero(Line::PreferredDividends, &r.filed);
                    self.whole_year(r, Line::PreferredDividends, already.clone(), pd);
                    let done = self.formula("CommonIncome", Some(&r.filed), "Net income to common", Money, "net income less preferred dividends", own - already);
                    self.formula("CommonIncome", here, "Net income to common", Money, &format!("{} as reported, and {} as forecast", r.filed, r.left), done + common)
                }
            };

            // Of the first year, only what falls after the latest balance sheet is still to come.
            let earned = match reported {
                Some(d) => {
                    let (key, label) = ("IncomeReported", "Net income already reported");
                    let done = if first {
                        let already = self.line(Line::PreferredDividends, &bs).map_or(Expr::Num(0.0), Expr::from);
                        self.formula(key, here, label, Money, "to common, from the latest quarterly report", d - already)
                    } else {
                        self.given(key, here, label, Money, "from the latest quarterly report, which covers part of the first year only", 0.0)
                    };
                    self.formula("IncomeAhead", here, "Net income still to come", Money, "the full year less what has been reported", common - done)
                }
                None => {
                    let part = self.find("YearPart", p).unwrap();
                    self.formula("IncomeAhead", here, "Net income still to come", Money, "by days, where the first year is part reported", common * part)
                }
            };
            let (equity, start) = if first { (opening, assets0.clone()) } else { (self.find("CommonEquity", &open).unwrap(), Expr::from(before)) };
            // Equity follows from the assets it has to stand behind; the rest is paid out.
            let close = self.formula("CommonEquity", here, "Common equity", Money, "what the capital ratio needs, plus goodwill and intangibles", target * (assets - held) + held);
            let out = self.formula("Distributions", here, "Paid out to shareholders", Money, "dividends and buybacks, less new shares: profit not needed to keep the capital ratio", equity + earned - close);
            let parent = self.formula("ParentEquity", here, "Shareholders' equity", Money, "", close + preferred);
            if has_minority {
                self.formula("MinorityEquity", here, "Minority interests", Money, "their profit is taken to be paid to them", minority.clone());
            }
            let owing = if first { or_zero(self, Line::TotalAssets) - or_zero(self, Line::ParentEquity) - minority.clone() } else { self.line(Line::TotalLiabilities, &open).unwrap().into() };
            let liabilities = self.formula("TotalLiabilities", here, "Total liabilities", Money, "borrowed as needed: growth in assets that kept profit does not cover", owing + (assets - start) - (earned - out));
            if let Some(share) = deposits {
                let d = self.formula("Deposits", here, "Deposits", Money, "", liabilities * share);
                self.formula("OtherLiabilities", here, "Other funding & liabilities", Money, "", liabilities - d);
            }
            let total = self.formula("TotalLiabilitiesEquity", here, Line::TotalLiabilitiesEquity.label(), Money, "", liabilities + parent + minority.clone());
            self.formula("BalanceCheck", here, "Balance check", Money, "zero when the statements agree", assets - total);
            self.bank_ratios(p, Some(&open));
            if let Some(r) = part {
                self.part_ratios(r, Line::PretaxIncome);
            }
            open = p.clone();
        }
        BankPlan { labels, growth_shift, margin_shift, terminal_growth, opening, tangible, rest }
    }

    pub fn bank_value(&mut self, cap: &BankCapital, plan: &BankPlan) -> Keys {
        use Unit::*;
        let bs_date = self.s.column(self.balance).end;
        let rate = cap.rate;
        let (mut worth, mut handed) = (vec![], vec![]);
        let mut open = plan.opening;
        for p in &plan.labels {
            let here = Some(p.as_str());
            let (earned, span, when) = (self.find("IncomeAhead", p).unwrap(), self.find("YearPart", p).unwrap(), self.years_to_end(p));
            let x = self.formula("ExcessReturn", here, "Excess return", Money, "net income beyond the cost of equity on opening book value", excess_income(earned, open, rate, span));
            let note = format!("counted at the year end, back to the {} balance sheet date", bs_date.format("%-d %b %Y"));
            worth.push(Expr::from(self.formula("PresentValue", here, "Present value", Money, &note, x * discount(rate, when))));
            let out = self.find("Distributions", p).unwrap();
            handed.push(Expr::from(self.formula("DistributionNow", here, "Present value of what is paid out", Money, "", out * discount(rate, when))));
            open = self.find("CommonEquity", p).unwrap();
        }
        let final_year = plan.labels.last().unwrap().clone();
        let end = self.years_to_end(&final_year);
        let final_income = self.find("CommonIncome", &final_year).unwrap();
        let near = self.formula("ValueOfForecast", None, "Excess returns, forecast years", Money, "", sum(worth));

        // Afterwards: what the equity in place goes on earning, and what new equity earns.
        let extra = self.input("NewReturnSpread", None, "Return on new equity, over its cost", Percent, "default: nothing; growth after the forecast then adds no value", 0.0);
        let kept = self.input("ReturnKept", None, "Excess return kept after the forecast", Percent, "default: all of the final year's; at 0% returns fall to the cost of equity at once", 1.0);
        let g = plan.terminal_growth;
        let growth = self.formula("LongRunGrowth", None, "Long-run growth used", Percent, "", g);
        let gap = self.least_gap();
        let later = self.formula("TerminalValue", None, "Equity value at the end", Money, "final-year profit grown for ever, less what growth needs kept back", terminal_value(final_income.into(), growth.into(), rate + extra, rate.into(), gap.into()));
        let beyond = self.formula("TerminalExcess", None, "Excess value at the end", Money, "equity value above book value, times the share kept", (later - open) * kept);
        let far = self.formula("ValueOfTerminal", None, "Excess returns afterwards", Money, "", beyond * discount(rate, end));
        let equity = self.formula("EquityAtBalance", None, "Equity value at balance sheet date", Money, "book value plus every excess return", plan.opening + near + far);
        self.formula("TerminalShare", None, "Later years' share of value", Percent, "", far / equity);

        // The same thing from the cash shareholders receive.
        let paid = self.formula("DistributionValue", None, "Value from distributions", Money, "present value of everything paid out, and of equity at the end; has to equal the value above", sum(handed) + (open + beyond) * discount(rate, end));
        self.formula("ValueCheck", None, "Difference between the two", Money, "zero when they agree", equity - paid);

        // To today.
        let elapsed = self.cells["Elapsed"];
        let last = self.s.last_annual();
        let total = self.s.get(Line::Dividends, last).is_some_and(|x| x.facts.iter().any(|f| &*f.tag == "PaymentsOfDividends"));
        let dividends = -self.past(Line::Dividends, last).unwrap_or(0.0) - if total { self.past(Line::PreferredDividends, last).unwrap_or(0.0) } else { 0.0 };
        let dividends = self.input("DividendsPaid", None, "Common dividends, a year", Money, "default: last year's; paid out since the balance sheet, so no longer in the shares", dividends.max(0.0));
        let to_date = |e: Expr| e * pow(1.0 + Expr::from(rate), elapsed) - dividends * elapsed;
        let note = format!("rolled forward to {} at the cost of equity, less dividends over that time", self.price_date.format("%-d %b %Y"));
        let now = self.formula("EquityValue", None, "Equity value", Money, &note, to_date(equity.into()));
        let value = self.per_share(cap.market.shares, now);
        let price = cap.market.price;
        let upside = self.formula("Upside", None, "Value over price", Percent, "", value / price - 1.0);

        // Against the market.
        let worth = cap.market.equity;
        self.formula("ValueToBook", None, "Value ÷ book", Multiple, "", equity / plan.opening);
        let multiple = self.formula("MarketToBook", None, "Market price ÷ book", Multiple, "common equity on the latest balance sheet", worth / plan.opening);
        self.formula("MarketToTangible", None, "Market price ÷ tangible book", Multiple, "", if_gt(plan.tangible, 0.0, worth / plan.tangible, f64::NAN));
        if let (Some(all), Some(pref)) = (self.line(Line::NetIncome, "LTM"), self.line(Line::PreferredDividends, "LTM")) {
            self.formula("MarketPe", None, "Market price ÷ earnings", Multiple, "last twelve months, after preferred dividends", if_gt(all, pref, worth / (all - pref), f64::NAN));
        }
        self.formula("ImpliedReturn", None, "Return on equity the price implies", Percent, "earned for ever while growing at the terminal rate", g + (rate - g) * multiple);
        let shift = self.input("ExitShift", None, "Price ÷ book at the end, change from today", Multiple, "default: today's own multiple, unchanged", 0.0);
        let exit_multiple = self.formula("ExitMultiple", None, "Price ÷ book at the end", Multiple, "what the market pays today, not a view of what it should", multiple + shift);
        let exit = self.formula("ExitEquity", None, "Equity value, multiple method", Money, "forecast excess returns, then sold at that multiple", plan.opening + near + (exit_multiple - 1.0) * open * discount(rate, end));
        let exit_value = self.exit_per_share(cap.market.shares, to_date(exit.into()));
        let _ = cap.cost_of_equity;
        Keys {
            price,
            value,
            upside,
            wacc: rate,
            wacc_shift: cap.shift,
            terminal_growth: g,
            ronic: extra,
            growth_shift: plan.growth_shift,
            margin_shift: plan.margin_shift,
            enterprise: equity,
            exit_value,
            exit_multiple,
        }
    }
}

fn share_at(w: &Work, l: Line, c: tieout_data::Col) -> Option<f64> {
    Some(w.past(l, c)? / w.past(Line::TotalAssets, c)?)
}
