//! Merger: this company buys another. What it pays with, what that does to earnings per
//! share, and the combined balance sheet.

use tieout_data::Line;
use tieout_engine::{CellId, Expr, Unit, if_gt, max, min, sum};

use crate::company::Work;
use crate::forecast::Plan;
use crate::party::{Figures, Party};

/// Years shown after closing.
const YEARS: usize = 5;

impl Work<'_> {
    pub fn merger(&mut self, t: &Party, plan: &Plan) -> Vec<String> {
        use Unit::*;
        let k = self.closing();
        // Only years that both forecasts cover.
        let covered = |i: usize| i == 0 || t.share_of_years(self.year_end_after(k + 1 + i)).is_some();
        let years: Vec<String> = plan.labels[k..].iter().take(YEARS).enumerate().take_while(|(i, _)| covered(*i)).map(|(_, l)| l.clone()).collect();
        let (buyer, target) = (self.ticker.clone(), t.ticker.clone());
        let price = self.cells["Price"];
        let tax = self.cells["MarginalTax"];
        let when = t.balance_date.format("%-d %b %Y").to_string();

        // Price.
        self.market_value(t);
        let seen = self.find("OtherPrice", &target).unwrap();
        let basic = self.find("OtherShares", &target).unwrap();
        let claims = self.find("OtherClaims", &target).unwrap();
        let premium = self.input("DealPremium", None, "Premium over today's price", Percent, "default: 30%, a round figure for a change of control", 0.30);
        let offer = self.formula("DealPrice", None, &format!("Price per {target} share"), PerShare, "", seen * (1.0 + Expr::from(premium)));
        let mut count = vec![Expr::from(basic)];
        if let Some(n) = t.unvested {
            count.push(self.about(t, "Unvested", None, "Unvested awards", Shares, "from the last annual report", Some(n)).into());
        }
        if let Some((n, strike)) = t.options {
            let n = self.about(t, "Options", None, "Options outstanding", Shares, "from the last annual report", Some(n));
            let strike = self.about(t, "Strike", None, "Average strike of options", PerShare, "from the last annual report", Some(strike));
            count.push(n * max(1.0 - strike / offer, 0.0));
        }
        let count = self.formula("DealShares", None, &format!("{target} shares bought"), Shares, "outstanding, unvested awards and in-the-money options, at the price offered", sum(count));
        let equity = self.formula("DealEquity", None, "Price of all shares", Money, "", offer * count);
        let whole = self.formula("DealEnterprise", None, "with its net debt", Money, "enterprise value paid", equity + claims);

        // What it is paid with.
        let stock = self.input("StockShare", None, "Paid in stock", Percent, "the rest in cash. default: half", 0.5);
        let offered = self.input("CashUsed", None, "Cash used", Money, &format!("from {buyer}'s own balance; the rest is borrowed. default: none"), 0.0);
        let fee = self.input("DealFee", None, "Fees", Percent, "of the price; expensed at closing. default: 1%", 0.01);
        let spread = self.input("BorrowSpread", None, "Extra interest on the new debt", Percent, &format!("above {buyer}'s cost of debt"), 0.0);
        let fees = self.formula("DealFees", None, "Fees paid", Money, "", fee * equity);
        let issued = self.formula("StockPaid", None, "New stock", Money, "no answer below none or above all of the price", if_gt(0.0, stock * (Expr::Num(1.0) - stock), f64::NAN, stock * equity));
        let need = equity - issued + fees;
        let liquid = ["BridgeCash", "BridgeShort"].iter().filter_map(|k| self.cells.get(*k).copied()).map(Expr::from);
        let available = self.formula(
            "AvailableCash",
            None,
            "Liquid funds above minimum",
            Money,
            "excludes strategic investments",
            max(sum(liquid.collect::<Vec<_>>()) - self.cells["MinimumCash"], 0.),
        );
        let cash = self.formula(
            "CashPaid",
            None,
            "Own cash",
            Money,
            &format!("never more than is needed, or than {buyer} has above its cash floor"),
            min(min(offered, need.clone()), available),
        );
        let debt = self.formula("MergerDebt", None, "New debt", Money, "not repaid within the years shown", max(need - cash, 0.0));
        let rate = self.formula("MergerRate", None, "Interest on new debt", Percent, "", self.cells["CostOfDebt"] + Expr::from(spread));
        let new_shares = self.formula("NewShares", None, &format!("New {buyer} shares"), Shares, "issued at today's price", issued / price);
        self.formula("ExchangeRatio", None, &format!("{buyer} shares per {target} share"), Number, "beside any cash", stock * offer / price);
        let own = self.shares_at(price);
        let own = self.formula("BuyerShares", None, &format!("{buyer} shares before"), Shares, "outstanding, unvested awards and in-the-money options at today's price; held flat, so that buybacks do not mix with the effect of the deal", own);
        let all = self.formula("PfShares", None, "Shares after", Shares, "", own + new_shares);
        self.formula("HoldersShare", None, &format!("Owned by {buyer}'s holders"), Percent, "", own / all);

        // Purchase price allocation.
        let book = self.about(t, "Book", None, "Shareholders' equity", Money, &format!("at {when}"), t.book_equity);
        let old_goodwill = self.about(t, "Goodwill", None, "Goodwill", Money, &if t.goodwill.is_some() { format!("at {when}") } else { "none reported".into() }, t.goodwill.or(Some(0.0)));
        let excess = self.formula("Excess", None, "Paid beyond net assets", Money, &format!("price less {target}'s book equity without its old goodwill"), equity - (book - old_goodwill));
        let share = self.input("WriteUp", None, "Share given to intangibles", Percent, "customer lists, brands and technology, beyond those already on the books; the rest is goodwill. default: 25%", 0.25);
        let life = self.input("WriteUpLife", None, "Years to write them off", Number, "default: 15", 15.0);
        let write_up = self.formula("WriteUpAmount", None, "Intangibles recognised", Money, "", share * max(excess, 0.0));
        let deferred = self.formula("MergerDeferredTax", None, "Deferred tax on them", Money, "their write-off is not deductible when shares are bought", tax * write_up);
        let goodwill = self.formula("MergerGoodwill", None, "New goodwill", Money, "", excess - write_up + deferred);

        // Earnings.
        let synergies = self.input("Synergies", None, "Yearly savings, once complete", Money, "before tax. default: none, so any gain is one you put in", 0.0);
        let integration = self.input("IntegrationCost", None, "Cost of integrating", Percent, "of a year's full savings. default: 100%", 1.0);
        let shift = self.input("TargetShift", None, &format!("{target}'s profit against forecast"), Percent, "", 0.0);
        let of_target = |w: &mut Self, under: &str, of: fn(&Figures) -> Option<f64>, i: usize| {
            let end = w.year_end_after(k + 1 + i);
            w.about_year(t, under, of, &years[i], end) * (1.0 + Expr::from(shift))
        };
        let closed = self.given("DealClose", None, "Forecast year of closing", Number, "the deal closes at that year's end; year zero is the last one reported", k as f64);
        for (i, p) in years.iter().enumerate() {
            let here = Some(p.as_str());
            let alone = self.find("NetIncome", p).unwrap();
            let eps = self.formula("OwnEps", here, &format!("{buyer} earnings per share, alone"), PerShare, "", alone / own);
            let theirs = of_target(self, "NetIncome", |f| f.net_income, i);
            let theirs = self.formula("TargetNet", here, &format!("{target} net income"), Money, &format!("restated to {buyer}'s fiscal year; Tieout's own forecast, not an analyst estimate"), theirs);
            let phase = self.input("Phase", here, "Share of savings reached", Percent, "default: a third, two thirds, then all", [1.0 / 3.0, 2.0 / 3.0][..].get(i).copied().unwrap_or(1.0));
            let timing = self.input("IntegrationTiming", here, "Integrating, share of its cost", Percent, "default: all in the first year", if i == 0 { 1.0 } else { 0.0 });
            let net_phase = self.formula("NetPhase", here, "Savings less integrating, share of a year", Percent, "", phase - integration * timing);
            let saved = self.formula("Savings", here, "Savings, less cost of integrating", Money, "before tax", synergies * net_phase);
            let interest = self.formula("MergerInterest", here, "Interest on new debt", Money, "", debt * rate);
            let cash_yield = self.find("CashYield", p).unwrap();
            let forgone = self.formula("ForgoneInterest", here, "Interest no longer earned", Money, "on the cash used", cash * cash_yield);
            let past = self.formula("DealYears", here, "Full years owned before", Number, "", self.find("YearCount", p).unwrap() - closed - 1.0);
            let wear = self.formula("MergerWear", here, "Write-off of intangibles", Money, "", if_gt(life, past, write_up / life * min(life - past, 1.0), 0.0));
            let keep = 1.0 - Expr::from(tax);
            let costs = sum([interest, forgone, wear].map(Expr::from));
            let net = self.formula("PfNetIncome", here, "Combined net income", Money, "adjustments taxed at the marginal rate; the limit on interest deductions is not applied", alone + theirs + (saved - costs.clone()) * keep.clone());
            let together = self.formula("PfEps", here, "Combined earnings per share", PerShare, "", net / all);
            let against = |x: Expr| if_gt(eps, 0.0, x / eps - 1.0, f64::NAN);
            self.formula("Accretion", here, "Change in earnings per share", Percent, "accretion when positive, dilution when negative", against(together.into()));
            self.formula("CashAccretion", here, "without the write-off", Percent, "the same change with the write-off of intangibles left out", against((net + wear * keep.clone()) / all));
            let short = eps * all - alone - theirs + costs * keep.clone();
            self.formula("BreakEven", here, "Yearly savings to break even", Money, "full yearly savings at which earnings per share do not change; negative when the deal adds without any", if_gt(net_phase, 0.0, short / keep.clone() / net_phase, f64::NAN));
            let profit = of_target(self, "OperatingIncome", |f| f.ebit, i);
            self.formula("DealReturn", here, "Return on the price paid", Percent, &format!("{target}'s operating income and the savings, after tax, over enterprise value and fees; compare with the cost of capital"), (profit + saved) * keep / (whole + fees));
        }

        let timing: Vec<_> = years.iter().map(|p| Expr::from(self.find("IntegrationTiming", p).unwrap())).collect();
        self.formula("TimingError", None, "Unallocated integration cost share", Percent, "annual cost shares must sum to 100%", sum(timing) - 1.);
        // Who brings what, in the first year.
        let first = years[0].clone();
        for (key, name, of) in [("Revenue", "revenue", (|f| f.revenue) as fn(&Figures) -> Option<f64>), ("Ebitda", "EBITDA", |f| f.ebitda), ("NetIncome", "net income", |f| f.net_income)] {
            let ours = self.find(key, &first).unwrap();
            let theirs = of_target(self, key, of, 0);
            let whole = ours + theirs;
            self.formula(&format!("Contribution{key}"), None, &format!("{buyer}'s part of {name}"), Percent, &format!("{first}, before savings"), if_gt(whole.clone(), 0.0, ours / whole, f64::NAN));
        }
        let their_cap = self.find("PeerCap", &target).unwrap();
        let our_cap = self.cells["MarketCap"];
        self.formula("ContributionCap", None, &format!("{buyer}'s part of market value"), Percent, "", our_cap / (our_cap + their_cap));

        // Combined balance sheet, from each company's latest.
        let bs = self.label(self.balance);
        let ours = |w: &Self, l: Line| w.opening(l, &bs).map_or(Expr::Num(0.0), Expr::from);
        let (assets, held, own_goodwill, own_equity, owed) = (ours(self, Line::TotalAssets), Expr::from(self.cells["BridgeAssets"]), ours(self, Line::Goodwill), ours(self, Line::ParentEquity), Expr::from(self.cells["Debt"]));
        let their = |w: &mut Self, key: &str, label: &str, v| w.about(t, key, None, label, Money, &format!("at {when}"), v);
        let (a, c, d) = (their(self, "Assets", "Total assets", t.assets), their(self, "Cash", "Cash & investments", t.cash), their(self, "Debt", "Debt", t.debt));
        let mut line = |key: &str, label: &str, note: &str, e: Expr| -> CellId { self.formula(key, None, label, Money, note, e) };
        let up = [
            line("PfCash", "Cash & investments", "", held.clone() + c - cash),
            line("PfOther", "Other assets", "", assets.clone() - held - own_goodwill.clone() + a - c - old_goodwill),
            line("PfWriteUps", "Intangibles recognised", "", write_up.into()),
            line("PfGoodwill", "Goodwill", "the target's old goodwill is replaced", own_goodwill + goodwill),
        ];
        let total = line("PfAssets", "Total assets", "", sum(up.map(Expr::from)));
        let borrowed = line("PfDebt", "Debt", "", owed.clone() + d + debt);
        let down = [
            borrowed,
            line("PfDeferredTax", "Deferred tax on intangibles", "", deferred.into()),
            line("PfLiabilities", "Other liabilities & outside owners", "", assets - owed - own_equity.clone() + a - d - book),
            line("PfEquity", "Shareholders' equity", "with the new stock, less fees", own_equity + issued - fees),
        ];
        line("PfCheck", "Assets less claims", "zero when the balance sheet balances", total - sum(down.map(Expr::from)));
        let ours = self.find("Ebitda", "LTM");
        let theirs = self.about(t, "Ebitda", Some("LTM"), "EBITDA", Money, "last twelve months, as filed with SEC", t.ltm.ebitda);
        if let Some(ours) = ours {
            let both = ours + theirs;
            self.formula("DealLeverage", None, "Debt ÷ EBITDA after", Multiple, "last twelve months, before savings", if_gt(both.clone(), 0.0, borrowed / both, f64::NAN));
        }
        years
    }
}
