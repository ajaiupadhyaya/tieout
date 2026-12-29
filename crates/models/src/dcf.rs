//! Valuation: free cash flow to the firm, terminal value, and the bridge to a share.

use tieout_data::Line;
use tieout_engine::{Expr, Unit, if_gt, max, min, pow, sum};

use crate::capital::Capital;
use crate::company::{Keys, Work};
use crate::forecast::Plan;

/// Present value today of one unit received after `years`.
pub fn discount(rate: impl Into<Expr>, years: impl Into<Expr>) -> Expr {
    pow(1.0 + rate.into(), -years.into())
}

/// Value, at the end of the last forecast year, of growing for ever after. Growth
/// has to be paid for: a share `growth ÷ return` of profit is reinvested. An error
/// when growth is not below the discount rate by more than `gap`, or the return is not positive.
pub fn terminal_value(profit: Expr, growth: Expr, ret: Expr, rate: Expr, gap: Expr) -> Expr {
    let flow = profit * (1.0 + growth.clone()) * (1.0 - growth.clone() / ret.clone());
    let value = flow / (rate.clone() - growth.clone());
    if_gt(min(rate - growth - gap, ret), 0.0, value, f64::NAN)
}

impl Work<'_> {
    pub fn valuation(&mut self, cap: &Capital, plan: &Plan) -> Keys {
        use Unit::*;
        let bs_col = self.balance;
        let bs = self.label(bs_col);
        let bs_date = self.s.column(bs_col).end;

        // Free cash flow for each full year.
        for p in &plan.labels {
            let here = Some(p.as_str());
            let f = |w: &Self, k: &str| w.find(k, p).unwrap();
            let (oi, rate, used) = (f(self, "OperatingIncome"), f(self, "TaxRate"), f(self, "OperatingLossesUsed"));
            let tax = self.formula("OperatingTax", here, "Tax on operating income", Money, "as if the company had no debt, after operating losses brought forward", rate * (max(oi, 0.0) - used));
            let (da, capex, wc) = (f(self, "Depreciation"), f(self, "Capex"), f(self, "OtherOperatingCash"));
            self.formula("FreeCashFlow", here, "Free cash flow", Money, "to all investors; stock compensation is not added back, because it is a real cost", oi - tax + da + capex + wc);
        }

        // Of the first year, only what falls after the latest balance sheet is still to come.
        let first = &plan.labels[0];
        let part_reported = self.s.year_to_date().is_some() && bs_col != self.s.last_annual();
        let have = |w: &Self, k: &str| w.find(k, &bs);
        let reported = have(self, "OperatingIncome").zip(have(self, "Depreciation")).zip(have(self, "Capex")).filter(|_| part_reported);
        for (i, p) in plan.labels.iter().enumerate() {
            let here = Some(p.as_str());
            let of = |w: &Self, k: &str| w.find(k, p).unwrap();
            let full = of(self, "FreeCashFlow");
            let (ahead, note) = match reported {
                Some(((oi, da), capex)) => {
                    let (rate, working, remaining) = (of(self, "TaxRate"), of(self, "OtherOperatingCash"), of(self, "OpenWorking"));
                    let (key, label) = ("FlowReported", "Cash flow already reported");
                    let done = if i == 0 {
                        self.formula(key, here, label, Money, "profit after tax, depreciation and capital expenditure from the latest quarterly report; filed cash adjustments before forecast working capital", oi - rate * max(oi, 0.0) + da + capex + working - remaining)
                    } else {
                        self.given(key, here, label, Money, "from the latest quarterly report, which covers part of the first year only", 0.0)
                    };
                    (full - done, "the full-year forecast less what has been reported")
                }
                None if part_reported => (full * of(self, "YearPart"), "by days; the quarterly report lacks a line needed to split the first year exactly"),
                None => (full.into(), "the whole year"),
            };
            self.formula("FlowAhead", here, "Cash flow still to come", Money, note, ahead);
        }

        let wacc = cap.wacc;
        let mut present = vec![];
        for p in &plan.labels {
            let (flow, when) = (self.find("FlowAhead", p).unwrap(), self.find("MidPoint", p).unwrap());
            let note = format!("on the {} balance sheet date, received on average in the middle of the year", bs_date.format("%-d %b %Y"));
            present.push(Expr::from(self.formula("PresentValue", Some(p), "Present value", Money, &note, flow * discount(wacc, when))));
        }
        let final_year = plan.labels.last().unwrap().clone();
        let near = self.formula("ValueOfForecast", None, "Forecast cash flows", Money, "", sum(present));

        // Terminal value two ways.
        let oi = self.find("OperatingIncome", &final_year).unwrap();
        let rate = plan.terminal_tax;
        let profit = self.formula("FinalProfit", None, "Final-year profit after tax", Money, "operating income taxed at the rate after the forecast", oi - rate * max(oi, 0.0));
        let past = self.mean(|w, c| {
            let (oi, tax, pre) = (w.past(Line::OperatingIncome, c)?, w.past(Line::IncomeTax, c)?, w.past(Line::PretaxIncome, c)?);
            let v = |l| w.past(l, c).unwrap_or(0.0);
            let capital = v(Line::ParentEquity) + v(Line::MinorityEquity) + v(Line::TemporaryEquity) + v(Line::ShortDebt) + v(Line::LongDebt)
                - v(Line::Cash) - v(Line::ShortInvestments)
                // Stakes whose profit is in operating income belong in its capital too.
                - if w.s.operating_income_has_affiliates() { 0.0 } else { v(Line::LongInvestments) };
            let rate = if pre > 0.0 { (tax / pre).clamp(0.0, 0.35) } else { 0.25 };
            // With little or no capital of its own the return has no upper limit; the cap below applies.
            Some(if capital > 0.0 { oi * (1.0 - rate) / capital } else { 1.0 })
        });
        let ronic = past.unwrap_or(cap.rough_wacc).clamp(0., 0.40);
        let ronic = self.input("ReturnOnNew", None, "Return on new investment", Percent, "historical return capped at 40%, before competitive fade", ronic);
        let fade = self.input("ReturnFade", None, "Fade of excess return", Percent, "0 retains the spread, 100% earns the live WACC", 0.);
        let ronic = self.formula(
            "TerminalReturn",
            None,
            "Terminal incremental return",
            Percent,
            "historical return floored at current WACC, then faded",
            wacc + (1. - Expr::from(fade)) * max(ronic - wacc, 0.),
        );
        self.formula(
            "TerminalTaxError",
            None,
            "Terminal tax outside 0–100%",
            Number,
            "normalized tax must be between zero and one",
            if_gt(max(-rate, rate - 1.), 0., 1., 0.),
        );
        let g = plan.terminal_growth;
        let growth = self.formula("LongRunGrowth", None, "Long-run growth used", Percent, "", g);
        let gap = self.least_gap();
        let tv = self.formula("TerminalValue", None, "Terminal value, growth method", Money, "final-year profit grown for ever, less the reinvestment that growth needs", terminal_value(profit.into(), growth.into(), ronic.into(), wacc.into(), gap.into()));
        let (end, middle) = (self.years_to_end(&final_year), self.find("MidPoint", &final_year).unwrap());
        // Flows after the forecast also arrive mid-year, half a year sooner than the formula assumes.
        let far = self.formula("ValueOfTerminal", None, "Terminal value today", Money, "", tv * discount(wacc, middle));
        let enterprise = self.formula("EnterpriseValue", None, "Enterprise value", Money, "", near + far);
        self.formula("TerminalShare", None, "Terminal share of value", Percent, "", far / enterprise);

        // Bridge, at the latest balance sheet.
        let mut assets = vec![];
        for (l, key, label) in [
            (Line::Cash, "BridgeCash", "Cash"),
            (Line::ShortInvestments, "BridgeShort", "Short-term investments"),
            (Line::LongInvestments, "BridgeLong", "Long-term investments"),
        ] {
            if l == Line::LongInvestments && self.s.operating_income_has_affiliates() {
                continue;
            }
            if let Some(c) = self.opening(l, &bs) {
                assets.push(Expr::from(self.formula(key, None, label, Money, "at book value; market value may differ", c)));
            }
        }
        let book: Vec<Expr> = [Line::MinorityEquity, Line::TemporaryEquity].iter().filter_map(|&l| self.opening(l, &bs).map(Expr::from)).collect();
        let book = sum(book);
        let share = plan.minority;
        let bs_end = self.s.column(bs_col).end;
        let preferred = {
            use rust_decimal::prelude::ToPrimitive;
            let f = ["PreferredStockValue", "PreferredStockValueOutstanding"].iter().find_map(|t| Some((t, self.s.facts().instant(t, bs_end)?)));
            f.filter(|(_, f)| f.val.to_f64().is_some_and(|v| v > 0.0)).map(|(t, f)| {
                let r = self.s.facts().reference(t, f);
                self.filed("Preferred", None, "Preferred stock", Money, &tieout_data::Sourced { value: f.val, how: tieout_data::How::Reported, facts: vec![r] })
            })
        };
        let spare = self.formula("BridgeAssets", None, "Cash & investments", Money, "", sum(assets));
        let preferred = preferred.map_or(Expr::Num(0.0), Expr::from);
        // Book value badly understates outside owners of a profitable subsidiary.
        let whole = |ev: Expr| ev + spare - cap.debt - preferred.clone();
        let outside = self.formula("BridgeMinority", None, "Minority & redeemable interests", Money, "their share of profit applied to equity value, or book value if higher", max(share * whole(enterprise.into()), book.clone()));
        let claims = preferred.clone() + outside;
        let equity = self.formula("EquityAtBalance", None, "Equity value at balance sheet date", Money, "", enterprise + spare - cap.debt - claims);
        let elapsed = self.cells["Elapsed"];
        let dividends = self.find("Dividends", first).unwrap();
        let note = format!("rolled forward to {} at the cost of equity, less dividends over that time", self.price_date.format("%-d %b %Y"));
        let to_date = |e: Expr| e * pow(1.0 + Expr::from(cap.cost_of_equity), elapsed) + dividends * elapsed;
        let equity_now = self.formula("EquityValue", None, "Equity value", Money, &note, to_date(equity.into()));

        let value = self.per_share(cap.shares, equity_now);

        let upside = self.formula("Upside", None, "Value over price", Percent, "", value / cap.price - 1.0);

        // Exit multiple method, starting from the multiple the market pays today.
        let market_ev = self.formula("MarketEnterprise", None, "Enterprise value at market", Money, "market value of equity, plus debt, preferred and minorities, less cash and investments", self.cells["MarketCap"] + cap.debt + preferred.clone() + max(self.cells["MarketCap"] * share / (1.0 - Expr::from(share)), book.clone()) - spare);
        let ltm = self.find("Ebitda", "LTM");
        if let Some(e) = ltm {
            self.formula("MarketMultiple", None, "Market EV ÷ EBITDA", Multiple, "last twelve months", if_gt(e, 0.0, market_ev / e, f64::NAN));
        }
        if let Some(e) = self.line(Line::NetIncome, "LTM") {
            self.formula("MarketPe", None, "Market price ÷ earnings", Multiple, "last twelve months", if_gt(e, 0.0, self.cells["MarketCap"] / e, f64::NAN));
        }
        let final_ebitda = self.find("Ebitda", &final_year);
        let exit = match (self.find_plain_opt("MarketMultiple"), final_ebitda) {
            (Some(m), Some(e)) => {
                let shift = self.input("ExitShift", None, "Market multiple adjustment", Multiple, "default: today's own multiple, unchanged", 0.0);
                let x = self.formula("ExitMultiple", None, "Exit multiple", Multiple, "EV ÷ EBITDA in the final year", m + shift);
                Some((x, e))
            }
            _ => None,
        };
        let (exit_multiple, exit_value) = match exit {
            Some((x, e)) => {
                let t = self.formula("ExitTerminal", None, "Terminal value, multiple method", Money, "", x * e);
                let ev = self.formula("ExitEnterprise", None, "Enterprise value, multiple method", Money, "a multiple prices the business at the year end, so no mid-year adjustment", near + t * discount(wacc, end));
                let theirs = self.formula("ExitMinority", None, "Outside owners, multiple method", Money, "", max(share * whole(ev.into()), book.clone()));
                let v = self.exit_share(cap.shares, to_date(whole(ev.into()) - theirs));
                let normal = self.input(
                    "NormalizedMultiple",
                    None,
                    "Independent exit multiple",
                    Multiple,
                    "illustrative 10×. Replace with a through-cycle peer multiple",
                    10.,
                );
                let sale = self.formula("NormalizedTerminal", None, "Normalized terminal EV", Money, "independent multiple × final EBITDA", normal * e);
                let pv = self.formula("NormalizedEV", None, "Normalized enterprise value", Money, "year-end exit", near + sale * discount(wacc, end));
                let outside = self.formula(
                    "NormalizedMinority",
                    None,
                    "Normalized minority claims",
                    Money,
                    "same claim policy as other methods",
                    max(share * whole(pv.into()), book),
                );
                let equity = self.formula("NormalizedEquity", None, "Normalized equity today", Money, "at price date", to_date(whole(pv.into()) - outside));
                self.dilute(cap.shares, equity, ["NormalizedOptions", "NormalizedCount", "NormalizedValue"], "Value per share, independent exit");
                let half_year = || Expr::Num(1.0) / 2.0;
                self.formula("ImpliedMultiple", None, "Multiple implied by growth method", Multiple, "", tv * pow(1.0 + Expr::from(wacc), half_year()) / e);
                // Growth at which the growth method gives the same value: a quadratic.
                let target = self.formula("ImpliedTarget", None, "Terminal value to match", Money, "the multiple method's, half a year earlier", t * discount(wacc, half_year()));
                let a = self.formula("ImpliedA", None, "Quadratic: weight on growth squared", Money, "", profit / ronic);
                let half = self.formula("ImpliedB", None, "Quadratic: half the weight on growth", Money, "", (target + profit * (1.0 - 1.0 / Expr::from(ronic))) / 2.0);
                let c = self.formula("ImpliedC", None, "Quadratic: constant", Money, "", target * wacc - profit);
                let root = (half - pow(half * half - a * c, half_year())) / a;
                self.formula("ImpliedGrowth", None, "Growth implied by multiple", Percent, "", root);
                (x, v)
            }
            None => {
                let x = self.input("ExitMultiple", None, "Exit multiple", Multiple, "no EBITDA to apply a multiple to", f64::NAN);
                (x, self.formula("ExitValue", None, "Value per share, multiple method", PerShare, "", Expr::from(x)))
            }
        };
        let _ = (cap.risk_free, cap.cost_of_debt, cap.marginal_tax);
        Keys {
            price: cap.price,
            value,
            upside,
            wacc,
            wacc_shift: cap.wacc_shift,
            terminal_growth: g,
            ronic: self.cells["ReturnOnNew"],
            growth_shift: plan.growth_shift,
            margin_shift: plan.margin_shift,
            enterprise,
            exit_value,
            exit_multiple,
        }
    }

    /// Closer to growth than this, the discount rate would make a business worth almost any amount.
    pub fn least_gap(&mut self) -> tieout_engine::CellId {
        self.given("LeastGap", None, "Least gap between discount rate and growth", Unit::Percent, "below it the growth method means nothing, and shows an error", 0.001)
    }

    /// Value per share, with awards and options counted in.
    pub fn per_share(&mut self, shares: tieout_engine::CellId, equity_now: tieout_engine::CellId) -> tieout_engine::CellId {
        self.dilute(shares, equity_now, ["OptionShares", "DilutedCount", "ValuePerShare"], "Value per share")
    }

    fn dilute(
        &mut self,
        shares: tieout_engine::CellId,
        equity_now: tieout_engine::CellId,
        [option, count_key, value]: [&str; 3],
        label: &str,
    ) -> tieout_engine::CellId {
        use Unit::*;
        // Dilution by the treasury stock method, at the value per share itself.
        let (unvested, options) = self.awards();
        match options {
            None => {
                let d = self.formula(
                    count_key,
                    None,
                    "Diluted shares",
                    Shares,
                    "shares outstanding plus unvested awards",
                    unvested.map_or(Expr::from(shares), |u| shares + u),
                );
                self.formula(value, None, label, PerShare, "", equity_now / d)
            }
            Some((count, strike)) => {
                // Shares and value depend on each other. With E the equity, B the other shares, N
                // options and K their strike, the two equations solve to N × (E − K × B) ÷ (E + N × K).
                let plain = self.formula(
                    &format!("{count_key}Base"),
                    None,
                    "Shares before option exercise",
                    Shares,
                    "issued and unvested",
                    unvested.map_or(Expr::from(shares), |u| shares + u),
                );
                let extra = self.formula(
                    option,
                    None,
                    "Shares from options",
                    Shares,
                    "treasury stock method at the value per share, solved exactly",
                    if_gt(equity_now, strike * plain, count * (equity_now - strike * plain) / (equity_now + count * strike), 0.),
                );
                let d = self.formula(count_key, None, "Diluted shares", Shares, "shares outstanding, unvested awards and in-the-money options", plain + extra);
                self.formula(value, None, label, PerShare, "", equity_now / d)
            }
        }
    }

    pub fn exit_share(&mut self, shares: tieout_engine::CellId, equity: Expr) -> tieout_engine::CellId {
        let e = self.formula("ExitEquityNow", None, "Equity at exit multiple, today", Unit::Money, "independent of perpetuity assumptions", equity);
        self.dilute(shares, e, ["ExitOptionShares", "ExitDilutedCount", "ExitValue"], "Value per share, multiple method")
    }
    fn find_plain_opt(&self, key: &str) -> Option<tieout_engine::CellId> {
        self.cells.get(key).copied()
    }
}
