use tieout_data::Line;
use tieout_engine::{CellId, Expr, Unit, max, mean, min, sum};

use crate::capital::Capital;
use crate::company::{Defaults, Options, Work};
use crate::history::{OPERATING_ASSETS, OPERATING_LIABILITIES};
use crate::learned::{self, Report};
use crate::rest::Rest;
use crate::timing::over_the_year;

pub(crate) struct Plan {
    pub labels: Vec<String>,
    /// Name of the year after the last one.
    pub next_label: String,
    pub growth_shift: CellId,
    pub margin_shift: CellId,
    pub terminal_growth: CellId,
    pub minority: CellId,
    pub terminal_tax: CellId,
    /// The first year in its two parts, if some of it is reported.
    pub rest: Option<Rest>,
}

const LEARNED_GROWTH: &str = "default: how sales grew after reports like the latest one, learned from about 1,500 companies";
const LEARNED_COST: &str = "default: average of the last three years, scaled with the other costs to the margin that followed reports like the latest one";
const AVERAGE: &str = "default: average of the last three years";

impl Work<'_> {
    /// Three linked statements for each forecast year. Cash is the balancing item,
    /// with a revolver that is drawn only when cash would fall below its minimum.
    pub fn forecast(&mut self, o: &Options, cap: &Capital) -> Plan {
        use Unit::*;
        let last_col = self.s.last_annual();
        let last = self.label(last_col);
        let first_year = self.s.column(last_col).fiscal_year + 1;
        let revenue0 = self.past(Line::Revenue, last_col).unwrap();

        // Growth: the past three years, or this year's own pace once half of it is known.
        let past = self.recent(4);
        let average = match (past.first(), past.len()) {
            (Some(&a), n) if n >= 2 => {
                self.past(Line::Revenue, a).filter(|r| *r > 0.0).map_or(0.0, |r| (revenue0 / r).powf(1.0 / (n - 1) as f64) - 1.0)
            }
            _ => 0.0,
        }
        .clamp(-0.10, 0.30);
        let pace = self.s.year_to_date().zip(self.s.prior_year_to_date()).and_then(|(a, b)| {
            let half = (self.s.column(a).end - self.s.column(a).start).num_days() > 170;
            half.then_some(self.past(Line::Revenue, a)? / self.past(Line::Revenue, b)? - 1.0)
        });
        let rf = self.market.curve.as_ref().map(|c| c.value.at(10.0));
        let long_run = rf.map_or(0.025, |r| r.min(0.025)).max(0.0);
        let n = o.years.unwrap_or(if average > 0.10 { 10 } else { 5 }).clamp(3, 15);
        let label = |i: i32| format!("FY{:02}E", (first_year + i).rem_euclid(100));
        let labels: Vec<String> = (0..n as i32).map(label).collect();

        // What was learned by the day the latest annual report was filed, and nothing later.
        let filed_on = self.s.get(Line::Revenue, last_col).and_then(|x| x.facts.iter().map(|f| f.filed).max());
        let learned = match o.defaults {
            Defaults::Averages => vec![],
            Defaults::Learned => filed_on.and_then(learned::known).zip(Report::read(self.s)).and_then(|(l, r)| l.forecast(&r)).unwrap_or_default(),
        };

        if o.defaults == Defaults::Learned && learned.is_empty() {
            self.warnings.push("The learned forecast needs three years of sales and operating profit, so growth and margins are at the usual defaults".into());
        }

        let rest = self.rest_of(&labels[0]);
        if let Some(r) = &rest {
            self.rest_of_last_year(r);
        }

        let terminal_growth = self.input("TerminalGrowth", None, "Terminal growth", Percent, "default: 2.5%, or the risk-free rate if lower", long_run);
        let growth_shift = self.input("GrowthShift", None, "Growth, every year", Percent, "added to growth in every forecast year; what is already reported does not move", 0.0);
        let margin_shift = self.input("MarginShift", None, "Margin, every year", Percent, "added to operating margin in every forecast year; what is already reported does not move", 0.0);

        // Companies change how they split their costs, so every ratio has to come from the
        // same years on the same split, or a line would be counted twice or not at all.
        let named: Vec<Line> = [Line::CostOfRevenue, Line::Sga, Line::ResearchDevelopment].into_iter().filter(|&l| self.line(l, &last).is_some()).collect();
        let split = |w: &Self, c| -> Option<Vec<f64>> {
            let revenue = w.past(Line::Revenue, c).filter(|r| *r > 0.0)?;
            let mut v = named.iter().map(|&l| Some(w.past(l, c)? / revenue)).collect::<Option<Vec<f64>>>()?;
            let rest = 1.0 - w.past(Line::OperatingIncome, c)? / revenue - v.iter().sum::<f64>();
            v.push(rest);
            Some(v)
        };
        let years = self.recent(3);
        let asked = years.len();
        let splits: Vec<(String, Vec<f64>)> = years.into_iter().filter_map(|c| Some((self.label(c), split(self, c)?))).collect();
        let mean_split = |n: usize| if splits.is_empty() { f64::NAN } else { splits.iter().map(|s| s.1[n]).sum::<f64>() / splits.len() as f64 };
        let cost_note = match splits.len() {
            0 => "no source gives operating profit; type a value".to_string(),
            n if n < asked => format!("default: average of {}, the recent years that give operating profit and the same lines", splits.iter().map(|s| s.0.as_str()).collect::<Vec<_>>().join(" and ")),
            _ => AVERAGE.to_string(),
        };
        let mut costs: Vec<(usize, Line)> = named.iter().copied().enumerate().collect();
        if self.line(Line::OtherOperating, &last).is_some() || splits.is_empty() || mean_split(named.len()).abs() > 1e-6 {
            costs.push((named.len(), Line::OtherOperating));
        }
        let has_other = costs.len() > named.len();
        // What the average takes in can hold costs that will not come back. No tag tells them apart, so a person has to.
        let unusual: Vec<CellId> = splits
            .iter()
            .map(|(p, _)| {
                let x = self.input("UnusualCosts", Some(p), "Unusual costs", Money, "default: none. Type what the year's report calls one-off; the reported figures stay, and the forecast leaves it out", 0.0);
                let revenue = self.line(Line::Revenue, p).expect("the split has revenue");
                self.formula("UnusualRate", Some(p), "Unusual costs ÷ revenue", Percent, "", x / revenue)
            })
            .collect();
        let share = |w: &Self, l: Line| w.mean_share(l, Line::Revenue);
        // Where the reported months are kept apart, the ratios are for the months left. If the
        // quarterly report lacks too much for that, the first year's ratios take them in instead.
        let ytd = self.s.year_to_date().filter(|_| rest.is_none());
        let known = ytd.map_or(0.0, |c| ((self.s.column(c).end - self.s.column(last_col).end).num_days() as f64 / 365.0).clamp(0.0, 1.0));
        let first_share = |w: &Self, l: Line| {
            let average = share(w, l)?;
            let so_far = ytd.and_then(|c| Some(w.past(l, c)? / w.past(Line::Revenue, c)?)).filter(|x| x.is_finite());
            Some(so_far.map_or(average, |x| x * known + average * (1.0 - known)))
        };
        let split_so_far = ytd.and_then(|c| split(self, c));
        // A learned margin moves every cost by the same share. Months left of a part-reported year keep the
        // average: the learning was tested on whole years only.
        let part_reported = self.s.year_to_date().is_some();
        let usual_costs: f64 = (0..=named.len()).map(mean_split).sum();
        let learned_margin = |i: usize| learned.get(i).or(learned.last()).filter(|_| i > 0 || !part_reported).map(|a| a.margin);
        let to_learned = |i: usize| learned_margin(i).filter(|_| usual_costs > 0.0).map_or(1.0, |m| (1.0 - m) / usual_costs);
        let cost_rate = |n: usize, i: usize| match &split_so_far {
            Some(s) if i == 0 => s[n] * known + mean_split(n) * (1.0 - known),
            _ => mean_split(n) * to_learned(i),
        };
        let rate_for = |w: &Self, l: Line, i: usize| if i == 0 { first_share(w, l) } else { share(w, l) }.unwrap_or(0.0);
        let rate_note = |i: usize| if i == 0 && ytd.is_some() { "default: the months already reported as they are, and the three-year average for the rest" } else { AVERAGE };
        let has = |w: &Self, l: Line| w.line(l, &last).is_some();

        let tax = {
            let (mut paid, mut profit) = (0.0, 0.0);
            for c in self.recent(3) {
                if let (Some(t), Some(p)) = (self.past(Line::IncomeTax, c), self.past(Line::PretaxIncome, c))
                    && p > 0.0
                {
                    paid += t;
                    profit += p;
                }
            }
            if profit > 0.0 { (paid / profit).clamp(0.05, 0.35) } else { 0.25 }
        };
        let debt_at = |w: &Self, c| -> Option<f64> {
            let v: Vec<f64> = [Line::ShortDebt, Line::LongDebt].iter().filter_map(|&l| w.past(l, c)).collect();
            (!v.is_empty()).then(|| v.iter().sum())
        };
        let debt_rate = {
            let years = self.recent(4);
            let v: Vec<f64> = years
                .windows(2)
                .filter_map(|y| Some(self.past(Line::InterestExpense, y[1])? / ((debt_at(self, y[0])? + debt_at(self, y[1])?) / 2.0)))
                .filter(|r| r.is_finite())
                .collect();
            if v.is_empty() { cap.debt_rate_guess } else { (v.iter().sum::<f64>() / v.len() as f64).clamp(0.005, 0.12) }
        };
        let wear = {
            let years = self.recent(4);
            let v: Vec<f64> = years
                .windows(2)
                .filter_map(|y| Some((self.past(Line::Depreciation, y[1])? - self.past(Line::Amortization, y[1]).unwrap_or(0.0)) / self.past(Line::Ppe, y[0])?))
                .filter(|r| r.is_finite())
                .collect();
            if v.is_empty() { 0.10 } else { (v.iter().sum::<f64>() / v.len() as f64).clamp(0.0, 0.6) }
        };
        let of_income = |w: &Self, l: Line, top: f64| {
            let (mut paid, mut earned) = (0.0, 0.0);
            for c in w.recent(3) {
                if let Some(ni) = w.past(Line::NetIncome, c).filter(|x| *x > 0.0) {
                    paid -= w.past(l, c).unwrap_or(0.0);
                    earned += ni;
                }
            }
            if earned > 0.0 { (paid / earned).clamp(0.0, top) } else { 0.0 }
        };
        let payout = of_income(self, Line::Dividends, 1.5);
        let repurchase = of_income(self, Line::Buybacks, 2.0);
        let minority = {
            let v = self.mean(|w, c| Some(w.past(Line::MinorityIncome, c)? / w.past(Line::NetIncomeAll, c).filter(|x| *x > 0.0)?));
            v.unwrap_or(0.0).clamp(-0.5, 0.5)
        };
        let from_affiliates = |w: &Self, c| {
            let col = w.s.column(c);
            use rust_decimal::prelude::ToPrimitive;
            w.s.facts().duration("IncomeLossFromEquityMethodInvestments", col.start, col.end)?.val.to_f64()
        };
        let (affiliates, affiliates_note) = if self.s.operating_income_has_affiliates() {
            (0.0, "default: none, because operating income already contains affiliates' profit")
        } else if from_affiliates(self, last_col).is_none() {
            (0.0, "default: none; no affiliates' profit in the latest annual report")
        } else {
            (self.mean(from_affiliates).unwrap_or(0.0), "default: average share of affiliates' profit in the last three years that report it, taken as received in cash")
        };
        let yield_now = self.market.curve.as_ref().map_or(0.04, |c| c.value.at(0.25));
        let yield_note = if self.market.curve.is_some() { "default: three-month Treasury yield" } else { "default: 4%; no Treasury data available" };
        let floor = self.past(Line::Cash, last_col).unwrap_or(0.0).min(0.02 * revenue0);
        let minority = self.input("MinorityShare", None, "Outside owners' share of profit", Percent, "default: average of the last three years", minority);
        let terminal_tax = self.input("TerminalTax", None, "Tax rate after the forecast", Percent, "default: the full marginal rate; credits and low-tax profit abroad are not assumed to last for ever", 0.25);
        let min_cash = self.input("MinimumCash", None, "Minimum cash", Money, "default: 2% of revenue, or cash on hand if lower", floor);

        let average_interest = self.input("AverageInterest", None, "Interest on average balances", Switch, "1: on the average of the opening and closing balance; 0: on the opening balance alone", 1.0);
        let loss_limit = self.input("LossLimit", None, "Profit that old losses can shelter", Percent, "default: 80% of taxable profit, the federal limit", 0.80);
        self.timing(&labels);
        let known_part = (self.s.column(self.balance).end - self.s.column(last_col).end).num_days() as f64 / 365.0;
        // What the first forecast year opens with, where no filing shows a line for it.
        for c in self.recent(3) {
            let p = self.label(c);
            self.given("Revolver", Some(&p), "Revolver", Money, "whatever is drawn is in short-term debt", 0.0);
        }
        for l in [Line::Cash, Line::ParentEquity] {
            if self.line(l, &last).is_none() {
                self.given(l.key(), Some(&last), l.label(), Money, "not reported", 0.0);
            }
        }

        let last_learned = learned.last().map_or(0.0, |a| (a.growth - learned.len().checked_sub(2).map_or(0.0, |j| learned[j].growth)).exp_m1());
        let mut open = last.clone();
        for (i, p) in labels.iter().enumerate() {
            let here = Some(p.as_str());
            let i_f = i as f64;
            // The first year may be partly reported. Then its flows are forecast for the months
            // left, `q`, and its balances open from the latest report instead of the last year end.
            let part = rest.as_ref().filter(|_| i == 0);
            let q = part.map_or(p, |r| &r.left).clone();
            let ahead = Some(q.as_str());
            let start = part.map_or(&open, |r| &r.filed).clone();
            let held = |w: &Self, l: Line| if part.is_some() { w.opening(l, &start) } else { w.line(l, &start) };
            // Yearly amounts and rates count for the part of the year that is left.
            let year_part = self.find("YearPart", p).expect("every forecast year has its timing");
            let span = |e: Expr| if part.is_some() { e * year_part } else { e };

            // Income.
            let (g, note) = match pace {
                Some(x) if i == 0 => (x.clamp(-0.5, 1.0), if part.is_some() { "default: this year's growth so far, for the months left" } else { "default: this year's growth so far" }),
                _ if i < learned.len() => {
                    let before = i.checked_sub(1).map_or(0.0, |j| learned[j].growth);
                    ((learned[i].growth - before).exp_m1().clamp(-0.5, 1.0), LEARNED_GROWTH)
                }
                _ if !learned.is_empty() => (last_learned + (long_run - last_learned) * (i + 1 - learned.len()) as f64 / (n - learned.len()) as f64, "default: the last year learned, fading in a straight line to terminal growth"),
                _ => (average + (long_run - average) * i_f / (n - 1) as f64, "default: the three-year average, fading in a straight line to terminal growth"),
            };
            let g = self.input("GrowthRate", here, "Revenue growth", Percent, note, g);
            let r0 = self.line(Line::Revenue, &open).unwrap();
            let (growth_shock, margin_shock) = self.shocks(p);
            let mut changes = growth_shift + growth_shock;
            let mut squeeze = margin_shift + margin_shock;
            if !unusual.is_empty() {
                squeeze = squeeze + self.formula("UnusualRate", here, "Unusual costs ÷ revenue", Percent, "the average of those years, taken off the costs", mean(unusual.iter().copied()));
            }
            if self.s.year_to_date().is_some() && rest.is_none() {
                let open = self.given("StillOpen", here, "Share of the year not yet reported", Percent, "by days; changes to growth and margin count for this part only", if i == 0 { 1.0 - known } else { 1.0 });
                (changes, squeeze) = ((changes) * open, (squeeze) * open);
            }
            let before = part.map_or(r0, |r| self.line(Line::Revenue, &r.then).unwrap());
            let note = part.map_or(String::new(), |r| format!("{} with its growth", r.then));
            let rev = self.formula(Line::Revenue.key(), ahead, Line::Revenue.label(), Money, &note, before * (1.0 + g + changes));
            let sold = part.map(|r| self.line(Line::Revenue, &r.filed).unwrap());
            let year_rev = match part {
                Some(r) => self.whole_year(r, Line::Revenue, sold.unwrap(), rev),
                None => rev,
            };
            let mut spent = vec![];
            let mut named_so_far = vec![];
            for &(n, l) in &costs {
                let key = format!("{}Rate", l.key());
                let r = self.input(&key, here, &format!("{} ÷ revenue", l.label()), Percent, if i == 0 && split_so_far.is_some() && !splits.is_empty() { rate_note(0) } else if learned_margin(i).is_some() { LEARNED_COST } else { &cost_note }, cost_rate(n, i));
                let e = if l == Line::OtherOperating { rev * (r - squeeze.clone()) } else { rev * r };
                let c = self.formula(l.key(), ahead, l.label(), Money, "", e);
                spent.push(c);
                if let Some(x) = part {
                    let sold = sold.unwrap();
                    let done = if l == Line::OtherOperating {
                        let oi = self.line(Line::OperatingIncome, &x.filed).unwrap();
                        named_so_far.iter().fold(sold - oi, |e: Expr, &c: &CellId| e - c)
                    } else {
                        let c = self.so_far(x, l, Some((sold * r, "sales at the share forecast for the months left"))).unwrap();
                        named_so_far.push(c);
                        c.into()
                    };
                    self.whole_year(x, l, done, c);
                }
            }

            // Depreciation follows the assets, so it is settled before profit.
            let ppe0 = held(self, Line::Ppe);
            let wear_rate = self.input("DepreciationRate", here, "Depreciation ÷ opening PP&E", Percent, AVERAGE, wear);
            let depreciation = ppe0.map_or(Expr::Num(0.0), |x| span(wear_rate * x));
            let amortization = match (held(self, Line::Intangibles), self.past(Line::Amortization, last_col)) {
                (Some(x), Some(a)) => {
                    let yearly = self.input("AmortizationYearly", here, "Amortization of intangibles", Money, "default: last year's charge, until nothing is left to amortize", a.max(0.0));
                    let a = self.formula(Line::Amortization.key(), ahead, "Amortization charged", Money, "", min(span(yearly.into()), max(x, 0.0)));
                    self.formula(Line::Intangibles.key(), here, Line::Intangibles.label(), Money, "", x - a);
                    Some(a)
                }
                (Some(x), None) => {
                    self.formula(Line::Intangibles.key(), here, Line::Intangibles.label(), Money, "held flat; no amortization reported", x);
                    None
                }
                _ => None,
            };
            let da = self.formula(Line::Depreciation.key(), ahead, Line::Depreciation.label(), Money, "", amortization.map_or(depreciation.clone(), |a| depreciation.clone() + a));

            if let Some(r) = part {
                let done = self.line(Line::Depreciation, &r.filed).unwrap();
                self.whole_year(r, Line::Depreciation, done, da);
            }

            let mut e = spent.iter().fold(Expr::from(rev), |e, &c| e - c);
            if has(self, Line::Depreciation) {
                // The cost ratios carry depreciation at its past share of revenue. Anything
                // beyond that is a cost too, or it would be added back without being charged.
                let r = self.input("DepreciationInCosts", here, "Depreciation in the cost ratios", Percent, rate_note(i), rate_for(self, Line::Depreciation, i));
                let extra = self.formula("ExtraDepreciation", ahead, "Depreciation beyond past share", Money, "forecast depreciation and amortization, less the share of revenue already in the cost ratios", da - rev * r);
                e = e - extra;
                if let Some(r) = part {
                    self.formula("ExtraDepreciation", here, "Depreciation beyond past share", Money, &format!("of {}; what is reported already holds its own", r.left), extra);
                }
            }
            if !has_other {
                e = e + rev * squeeze;
            }
            let oi = self.formula(Line::OperatingIncome.key(), ahead, Line::OperatingIncome.label(), Money, "", e);
            let goods = self.find(Line::CostOfRevenue.key(), &q).map_or(Expr::Num(0.0), Expr::from);
            self.formula("OtherCosts", ahead, "Running costs", Money, "all of them, besides the cost of what is sold; no margin is so high that there are none", rev - oi - goods);
            let earned_so_far = part.map(|r| self.line(Line::OperatingIncome, &r.filed).unwrap());
            if let Some((r, done)) = part.zip(earned_so_far) {
                self.whole_year(r, Line::OperatingIncome, done, oi);
            }

            let interest = self.tear(Line::InterestExpense.key(), ahead, Line::InterestExpense.label(), Money, "on debt over the year; solved together with cash");
            let earned = self.tear("InterestIncome", ahead, "Interest income", Money, "on cash and investments over the year; solved together with cash");
            let left_of_year = if part.is_some() { (1.0 - known_part).clamp(0.0, 1.0) } else { 1.0 };
            let other = self.input(Line::OtherNonOperating.key(), ahead, "Other income", Money, affiliates_note, affiliates * left_of_year);
            let pretax = self.formula(Line::PretaxIncome.key(), ahead, Line::PretaxIncome.label(), Money, "", oi - interest + earned + other);
            let before_tax = part.map(|r| {
                let (all, tax) = (self.line(Line::NetIncomeAll, &r.filed).unwrap(), self.line(Line::IncomeTax, &r.filed).unwrap());
                self.so_far(r, Line::PretaxIncome, Some((all + tax, "net income and tax"))).unwrap()
            });
            // Tax is on the whole year: a loss in the months left takes off tax on profit already made.
            let taxable = |profit: CellId, done: Option<CellId>| match done {
                Some(d) => max(profit + d, 0.0) - max(d, 0.0),
                None => max(profit, 0.0),
            };
            let gain = |profit, done: Option<CellId>| if done.is_some() { max(taxable(profit, done), 0.0) } else { taxable(profit, done) };

            // Losses carry forward and shelter part of later profit.
            let losses = if i == 0 {
                self.input("LossesBroughtForward", here, "Losses brought forward", Money, "default: none; enter any usable federal losses from the tax note", 0.0)
            } else {
                let (b, u, l) = (self.find("LossesBroughtForward", &open).unwrap(), self.find("LossesUsed", &open).unwrap(), self.line(Line::PretaxIncome, &open).unwrap());
                self.formula("LossesBroughtForward", here, "Losses brought forward", Money, "", b - u + max(-l, 0.0))
            };
            // Free cash flow needs its own count: the tax that interest saves is already in the
            // cost of capital, so losses caused by interest must not shelter operating income.
            let losses_op = match (self.find("OperatingLosses", &open), self.find("OperatingLossesUsed", &open)) {
                (Some(before), Some(u)) => before - u + max(-self.line(Line::OperatingIncome, &open).unwrap(), 0.0),
                _ => losses.into(),
            };
            let losses_op = self.formula("OperatingLosses", here, "Operating losses brought forward", Money, "losses before interest, for the tax in free cash flow", losses_op);
            self.formula("OperatingLossesUsed", here, "Operating losses used", Money, "within the limit on operating income", min(losses_op, loss_limit * gain(oi, earned_so_far)));
            let used = self.formula("LossesUsed", here, "Losses used", Money, "within the limit on taxable profit", min(losses, loss_limit * gain(pretax, before_tax)));
            let rate = self.input("TaxRate", here, "Tax rate", Percent, "default: tax over pre-tax profit in the profitable years of the last three, kept between 5% and 35%", tax);
            let (note, due) = match part {
                Some(r) => ("on the profit of the whole year; a loss takes back no more tax than was booked so far", max(rate * (taxable(pretax, before_tax) - used), -max(self.line(Line::IncomeTax, &r.filed).unwrap(), 0.0))),
                None => ("no refund is booked for a loss", rate * (taxable(pretax, before_tax) - used)),
            };
            let t = self.formula(Line::IncomeTax.key(), ahead, Line::IncomeTax.label(), Money, note, due);
            let all = self.formula(Line::NetIncomeAll.key(), ahead, Line::NetIncomeAll.label(), Money, "", pretax - t);
            let outside = self.formula(Line::MinorityIncome.key(), ahead, Line::MinorityIncome.label(), Money, "paid out in full", all * minority);
            let ni = self.formula(Line::NetIncome.key(), ahead, Line::NetIncome.label(), Money, "", all - outside);
            if let (Some(r), Some(before_tax)) = (part, before_tax) {
                let filed = |w: &Self, l: Line| w.line(l, &r.filed);
                let owed = self.debt(&r.filed).unwrap_or(cap.debt.into());
                let rate = self.input("DebtRate", here, "Interest ÷ average debt", Percent, "default: average of the last three years, kept between 0.5% and 12%", debt_rate);
                let paid = self.so_far(r, Line::InterestExpense, Some((rate * owed * (1.0 - Expr::from(year_part)), "interest on the debt in that report"))).unwrap();
                let got = filed(self, Line::InterestIncome);
                self.whole_year(r, Line::InterestExpense, paid, interest);
                self.whole_year(r, Line::InterestIncome, got.map_or(Expr::Num(0.0), Expr::from), earned);
                let rest = before_tax - earned_so_far.unwrap() + paid;
                self.whole_year(r, Line::OtherNonOperating, got.map_or(rest.clone(), |g| rest - g), other);
                self.whole_year(r, Line::PretaxIncome, before_tax, pretax);
                let done = filed(self, Line::IncomeTax).unwrap();
                self.whole_year(r, Line::IncomeTax, done, t);
                let (whole, own) = (filed(self, Line::NetIncomeAll).unwrap(), filed(self, Line::NetIncome).unwrap());
                if self.past(Line::OtherAfterTax, self.balance).is_some_and(|x| x != 0.0) {
                    self.formula(Line::OtherAfterTax.key(), here, Line::OtherAfterTax.label(), Money, "as reported so far; none is forecast", filed(self, Line::OtherAfterTax).unwrap());
                }
                self.whole_year(r, Line::NetIncomeAll, whole, all);
                self.whole_year(r, Line::MinorityIncome, whole - own, outside);
                self.whole_year(r, Line::NetIncome, own, ni);
            }

            // Operating balances.
            let base = self.line(Line::CostOfRevenue, p).unwrap_or(year_rev);
            for (l, key, label, on, past_on) in [
                (Line::Receivables, "ReceivableDays", "Receivable days", year_rev, Line::Revenue),
                (Line::Inventory, "InventoryDays", "Inventory days", base, Line::CostOfRevenue),
                (Line::Payables, "PayableDays", "Payable days", base, Line::CostOfRevenue),
            ] {
                if !has(self, l) {
                    continue;
                }
                let past_on = if has(self, past_on) { past_on } else { Line::Revenue };
                let d = self.input(key, here, label, Days, AVERAGE, self.mean_share(l, past_on).unwrap_or(0.0) * 365.0);
                self.formula(l.key(), here, l.label(), Money, "", on * d / 365.0);
            }
            for l in OPERATING_ASSETS.into_iter().chain(OPERATING_LIABILITIES) {
                if has(self, l) && self.line(l, p).is_none() {
                    let before = self.line(l, &open).unwrap();
                    self.formula(l.key(), here, l.label(), Money, "grows with revenue", before * year_rev / r0);
                }
            }
            self.net_operating_assets_only(p);

            // Fixed assets.
            let rate = self.input("CapexRate", here, "Capital expenditure ÷ revenue", Percent, rate_note(i), -rate_for(self, Line::Capex, i));
            let settle = self.input("CapexFade", here, "Shift to long-run spending", Percent, "how far capital expenditure has moved from its past share of revenue to what long-run growth needs; default: an equal step each year", i_f / n as f64);
            let need = depreciation.clone() + span(terminal_growth * ppe0.map_or(Expr::Num(0.0), Expr::from));
            let spend = (1.0 - Expr::from(settle)) * (rev * rate) + settle * need;
            let capex = self.formula(Line::Capex.key(), ahead, Line::Capex.label(), Money, "moves year by year from the historical share of revenue to what terminal growth needs", -spend);
            if let Some(x) = ppe0 {
                self.formula(Line::Ppe.key(), here, Line::Ppe.label(), Money, "", x - capex - depreciation);
            }
            for l in [Line::Goodwill, Line::Trademarks, Line::ShortInvestments, Line::LongInvestments, Line::TemporaryEquity, Line::MinorityEquity] {
                if let Some(x) = held(self, l) {
                    self.formula(l.key(), here, l.label(), Money, "held flat", x);
                }
            }

            // Cash flow. Working capital runs from one year end to the next; what the months left
            // have to make up for depends on where it stands in the latest report.
            self.formula(Line::CfNetIncome.key(), ahead, Line::CfNetIncome.label(), Money, "", all);
            let stock_rate = has(self, Line::StockComp).then(|| self.input("StockCompRate", here, "Stock compensation ÷ revenue", Percent, rate_note(i), rate_for(self, Line::StockComp, i)));
            let stock = stock_rate.map(|r| self.formula(Line::StockComp.key(), ahead, Line::StockComp.label(), Money, "", rev * r));
            let ends = self.find("NetOperating", p);
            let change = |from: Option<CellId>| ends.zip(from).map_or(Expr::Num(0.0), |(a, b)| b - a);
            let planned = change(self.find("NetOperating", &open));
            self.formula("WorkingChange", here, "Working capital & other", Money, "fall in net operating assets from one year end to the next", planned);
            let from = match part {
                Some(r) => ends.map(|_| self.net_operating_in(r)),
                None => self.find("NetOperating", &open),
            };
            let working = self.formula(Line::OtherOperatingCash.key(), ahead, Line::OtherOperatingCash.label(), Money, "fall in net operating assets", change(from));
            let cfo = self.formula(Line::OperatingCash.key(), ahead, Line::OperatingCash.label(), Money, "", sum([all.into(), da.into(), stock.map_or(Expr::Num(0.0), Expr::from), working.into()]));
            let cfi = self.formula(Line::InvestingCash.key(), ahead, Line::InvestingCash.label(), Money, "no acquisitions are assumed", capex);

            let payout = self.input("PayoutRate", here, "Dividends ÷ net income", Percent, AVERAGE, payout);
            let dividends = self.formula(Line::Dividends.key(), ahead, Line::Dividends.label(), Money, "none in a loss year", -(payout * max(ni, 0.0)));
            let debt0: Vec<(Line, CellId)> = [Line::ShortDebt, Line::LongDebt].iter().filter_map(|&l| Some((l, held(self, l)?))).collect();
            let mut borrowed = Expr::Num(0.0);
            for &(l, d) in &debt0 {
                if part.is_some() {
                    self.formula(l.key(), here, l.label(), Money, "as last reported, refinanced as it matures", d);
                } else {
                    let now = self.formula(l.key(), here, l.label(), Money, "refinanced as it matures, and grows with revenue", d * year_rev / r0);
                    borrowed = borrowed + (now - d);
                }
            }
            let cash0 = held(self, Line::Cash).map_or(Expr::Num(0.0), Expr::from);
            let revolver0 = self.find("Revolver", &open).filter(|_| part.is_none()).map_or(Expr::Num(0.0), Expr::from);
            let available = self.formula("CashAvailable", ahead, "Cash before buybacks", Money, "after dividends, borrowing and minority payouts", cash0.clone() + cfo + cfi + dividends - outside + borrowed.clone());
            let r = self.input("BuybackRate", here, "Buybacks ÷ net income", Percent, "default: average of the last three years, but only as far as cash allows", repurchase);
            let buyback = self.formula(Line::Buybacks.key(), ahead, Line::Buybacks.label(), Money, "limited to cash above the minimum, after repaying the revolver", -min(r * max(ni, 0.0), max(available - min_cash - revolver0.clone(), 0.0)));
            let revolver = self.formula("Revolver", here, "Revolver", Money, "drawn when cash would fall below the minimum, repaid as soon as it can be", max(revolver0.clone() + min_cash - (available + buyback), 0.0));
            let financing = self.formula(Line::OtherFinancingCash.key(), ahead, Line::OtherFinancingCash.label(), Money, "change in debt and revolver, less minority payouts", borrowed + revolver - revolver0.clone() - outside);
            let cff = self.formula(Line::FinancingCash.key(), ahead, Line::FinancingCash.label(), Money, "", dividends + buyback + financing);
            let net = self.formula(Line::NetCashChange.key(), ahead, Line::NetCashChange.label(), Money, "", cfo + cfi + cff);
            let cash = self.formula(Line::Cash.key(), here, Line::Cash.label(), Money, "", cash0.clone() + net);
            if let Some(r) = part {
                let filed = |w: &Self, l: Line| w.line(l, &r.filed);
                let total = |w: &Self, l: Line| Expr::from(filed(w, l).expect("the report was checked for it"));
                let sold = sold.unwrap();
                let profit = filed(self, Line::CfNetIncome).or(filed(self, Line::NetIncomeAll)).unwrap();
                self.whole_year(r, Line::CfNetIncome, profit, all);
                let paid = stock_rate.map(|x| self.so_far(r, Line::StockComp, Some((sold * x, "sales at the share forecast for the months left"))).unwrap());
                if let Some((done, left)) = paid.zip(stock) {
                    self.whole_year(r, Line::StockComp, done, left);
                }
                let known = Expr::from(profit) + total(self, Line::Depreciation) + paid.map_or(Expr::Num(0.0), Expr::from);
                self.whole_year(r, Line::OtherOperatingCash, total(self, Line::OperatingCash) - known, working);
                self.whole_year(r, Line::OperatingCash, total(self, Line::OperatingCash), cfo);
                let spent = self.so_far(r, Line::Capex, Some((-(sold * rate), "sales at the share forecast for the months left"))).unwrap();
                self.whole_year(r, Line::Capex, spent, capex);
                let mut others = total(self, Line::InvestingCash) - spent;
                if let Some(bought) = filed(self, Line::Acquisitions) {
                    self.formula(Line::Acquisitions.key(), here, Line::Acquisitions.label(), Money, "as reported so far; none are forecast", bought);
                    others = others - bought;
                }
                self.formula(Line::OtherInvestingCash.key(), here, Line::OtherInvestingCash.label(), Money, "as reported so far; none is forecast", others);
                self.whole_year(r, Line::InvestingCash, total(self, Line::InvestingCash), cfi);
                let own = filed(self, Line::NetIncome).unwrap();
                let shared = has(self, Line::Dividends).then(|| self.so_far(r, Line::Dividends, Some((-(payout * max(own, 0.0)), "net income at the share forecast for the months left"))).unwrap());
                let returned = filed(self, Line::Buybacks);
                let or_none = |c: Option<CellId>| c.map_or(Expr::Num(0.0), Expr::from);
                self.whole_year(r, Line::Dividends, or_none(shared), dividends);
                self.whole_year(r, Line::Buybacks, or_none(returned), buyback);
                self.whole_year(r, Line::OtherFinancingCash, total(self, Line::FinancingCash) - or_none(shared) - or_none(returned), financing);
                self.whole_year(r, Line::FinancingCash, total(self, Line::FinancingCash), cff);
                if let Some(fx) = filed(self, Line::CurrencyEffect) {
                    self.formula(Line::CurrencyEffect.key(), here, Line::CurrencyEffect.label(), Money, "as reported so far; none is forecast", fx);
                }
                self.whole_year(r, Line::NetCashChange, total(self, Line::NetCashChange), net);
                self.formula("WorkingSwing", here, "Working capital swing left out", Money, "what the months left would bring if working capital went back to its usual level at the year end, beyond the plan's own pace; not counted in value, because it may not", working - self.find("WorkingChange", p).unwrap() * year_part);
            }

            // Interest on average balances closes the loop.
            let idle = |w: &Self, now: bool| if now { w.or_zero(Line::ShortInvestments, p) } else { held(w, Line::ShortInvestments).map_or(Expr::Num(0.0), Expr::from) };
            let r = self.input("CashYield", here, "Yield on cash", Percent, yield_note, yield_now);
            let mean = over_the_year(cash0 + idle(self, false), cash + idle(self, true), average_interest);
            self.b.define(earned, span(r * max(mean, 0.0)));
            let owed = sum(debt0.iter().map(|x| Expr::from(x.1)));
            let r = match self.find("DebtRate", p) {
                Some(c) => c,
                None => self.input("DebtRate", here, "Interest ÷ average debt", Percent, "default: average of the last three years, kept between 0.5% and 12%", debt_rate),
            };
            self.b.define(interest, span(r * over_the_year(owed + revolver0, self.debt(p).unwrap_or(Expr::Num(0.0)) + revolver, average_interest)));

            // Equity and totals.
            let e0 = held(self, Line::ParentEquity).map_or(Expr::Num(0.0), Expr::from);
            self.formula(Line::ParentEquity.key(), here, Line::ParentEquity.label(), Money, "opening equity, plus profit and stock compensation, less dividends and buybacks", e0 + ni + dividends + buyback + stock.map_or(Expr::Num(0.0), Expr::from));
            self.balance_totals(p);
            self.profit_measures(&q);
            if part.is_some() {
                self.profit_measures(p);
            }
            self.ratios(p, Some(&open.clone()));
            if let Some(r) = part {
                self.part_ratios(r, Line::OperatingIncome);
            }
            open = p.clone();
        }
        Plan { labels, next_label: label(n as i32), growth_shift, margin_shift, terminal_growth, minority, terminal_tax, rest }
    }

    /// Working capital and other operating items in the latest report: whatever its other lines
    /// leave, so that a line the report does not name on its own is not lost.
    fn net_operating_in(&mut self, r: &Rest) -> CellId {
        let on = |w: &Self, l: Line| w.opening(l, &r.filed).map(Expr::from);
        let raised = [Line::ShortDebt, Line::LongDebt, Line::TemporaryEquity, Line::ParentEquity, Line::MinorityEquity];
        let owned = [Line::Cash, Line::ShortInvestments, Line::LongInvestments, Line::Ppe, Line::Goodwill, Line::Intangibles, Line::Trademarks];
        let from = sum(raised.into_iter().filter_map(|l| on(self, l)));
        let e = from - sum(owned.into_iter().filter_map(|l| on(self, l)));
        self.formula("OpeningOperating", None, "Net working capital & other, latest report", Unit::Money, &format!("{}: debt and equity, less cash, investments, fixed assets and goodwill", r.filed), e)
    }

    fn net_operating_assets_only(&mut self, p: &str) {
        let mut e = vec![];
        e.extend(OPERATING_ASSETS.iter().filter_map(|&l| self.line(l, p).map(Expr::from)));
        e.extend(OPERATING_LIABILITIES.iter().filter_map(|&l| self.line(l, p).map(|c| -c)));
        if !e.is_empty() {
            self.formula("NetOperating", Some(p), "Net working capital & other", Unit::Money, "operating assets less operating liabilities, without fixed assets, goodwill, cash or debt", sum(e));
        }
    }

    fn balance_totals(&mut self, p: &str) {
        use Line::*;
        let total = |w: &mut Self, l: Line, parts: &[Line], extra: Option<CellId>, note: &str| {
            let e = parts.iter().filter_map(|&x| w.line(x, p)).chain(extra).map(Expr::from).collect::<Vec<_>>();
            w.formula(l.key(), Some(p), l.label(), Unit::Money, note, sum(e))
        };
        total(self, CurrentAssets, &[Cash, ShortInvestments, Receivables, Inventory, OtherCurrentAssets], None, "");
        total(self, TotalAssets, &[CurrentAssets, Ppe, LeaseAssets, LongInvestments, Goodwill, Intangibles, Trademarks, OtherAssets], None, "");
        let revolver = self.find("Revolver", p);
        total(self, CurrentLiabilities, &[Payables, ShortDebt, OtherCurrentLiabilities], revolver, "includes the revolver");
        total(self, TotalLiabilities, &[CurrentLiabilities, LongDebt, LeaseLiabilities, OtherLiabilities], None, "");
        total(self, TotalLiabilitiesEquity, &[TotalLiabilities, TemporaryEquity, ParentEquity, MinorityEquity], None, "");
        let (a, l) = (self.line(TotalAssets, p).unwrap(), self.line(TotalLiabilitiesEquity, p).unwrap());
        self.formula("BalanceCheck", Some(p), "Assets less liabilities & equity", Unit::Money, "zero, or the rounding in the last filed balance sheet", a - l);
        let fixed: Vec<Expr> = [Ppe, Goodwill, Intangibles, Trademarks].iter().filter_map(|&l| self.line(l, p).map(Expr::from)).collect();
        if let Some(n) = self.find("NetOperating", p) {
            self.formula("InvestedCapital", Some(p), "Invested capital", Unit::Money, "", sum(fixed.into_iter().chain([n.into()])));
        }
    }
}
