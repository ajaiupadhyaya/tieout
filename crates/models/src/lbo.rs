//! Leveraged buyout of the company: sources and uses, a debt schedule that sweeps cash,
//! covenants, and the sponsor's return.

use tieout_data::Line;
use tieout_engine::{CellId, Expr, Unit, if_gt, max, min, pow, sum};

use crate::capital::Capital;
use crate::company::{Work, dated};
use crate::forecast::Plan;
use crate::timing::over_the_year;

/// Full years between closing and sale.
const HOLD: usize = 5;

impl Work<'_> {
    /// Shares a buyer has to pay for at a price: outstanding, unvested, and options in
    /// the money by the treasury stock method.
    pub fn shares_at(&self, price: CellId) -> Expr {
        let (unvested, options) = self.awards();
        let mut parts = vec![Expr::from(self.cells["BasicShares"])];
        parts.extend(unvested.map(Expr::from));
        parts.extend(options.map(|(n, k)| n * max(1.0 - k / price, 0.0)));
        sum(parts)
    }

    /// The operating side of the forecast, year by year, with one more year at terminal
    /// growth where the forecast stops short of the holding period.
    fn operations(&mut self, plan: &Plan, columns: &[String]) {
        use Unit::Money;
        let final_year = plan.labels.last().unwrap().clone();
        let grow = 1.0 + Expr::from(plan.terminal_growth);
        let lines = [
            ("BuyoutRevenue", "Revenue", "Revenue"),
            ("BuyoutEbitda", "Ebitda", "EBITDA"),
            ("BuyoutDepreciation", "Depreciation", "Depreciation & amortization"),
            ("BuyoutCapex", "Capex", "Capital expenditure"),
            ("BuyoutWorking", "OtherOperatingCash", "Working capital & other"),
            ("BuyoutOther", "OtherNonOperating", "Other income"),
            ("BuyoutPaidOut", "MinorityIncome", "Paid to outside owners"),
        ];
        for (i, p) in columns.iter().enumerate() {
            for (key, from, label) in lines {
                let (note, e) = match (self.find(from, p), i) {
                    (Some(c), _) => ("from the forecast".to_string(), Expr::from(c)),
                    (None, 0) => (String::new(), Expr::Num(0.0)),
                    (None, _) if key == "BuyoutWorking" => {
                        let e = self.find("NetOperating", &final_year).map_or(Expr::Num(0.0), |x| -(x * plan.terminal_growth));
                        (format!("one year beyond the forecast: {final_year} balances grown at terminal growth"), e)
                    }
                    (None, _) => {
                        let e = self.find(from, &final_year).map_or(Expr::Num(0.0), |c| c * grow.clone());
                        (format!("one year beyond the forecast: {final_year} at terminal growth"), e)
                    }
                };
                if i > 0 || matches!(key, "BuyoutRevenue" | "BuyoutEbitda") {
                    self.formula(key, Some(p), label, Money, &note, e);
                }
            }
        }
    }

    /// Operating, fixed and other long-lived assets that the deal leaves in place, without goodwill.
    fn assets_kept(&self, p: &str) -> Expr {
        let lines = [Line::Ppe, Line::Intangibles, Line::Trademarks, Line::LongInvestments];
        sum(self.find("NetOperating", p).into_iter().chain(lines.iter().filter_map(|&l| self.line(l, p))).map(Expr::from))
    }

    pub fn buyout(&mut self, cap: &Capital, plan: &Plan) -> Vec<String> {
        use Unit::*;
        let k = self.closing();
        let last = self.label(self.s.last_annual());
        let close = if k == 0 { last } else { plan.labels[k - 1].clone() };
        let final_year = plan.labels.last().unwrap().clone();
        let mut columns = vec![close.clone()];
        columns.extend(plan.labels[k..].iter().take(HOLD).cloned());
        if columns.len() <= HOLD {
            columns.push(plan.next_label.clone());
        }
        let hold = columns.len() - 1;
        self.operations(plan, &columns);
        let when = self.year_end_after(k).format("%-d %b %Y").to_string();
        let price = cap.price;
        let profit = self.find("BuyoutEbitda", &close).unwrap();

        // Price.
        let premium = self.input("OfferPremium", None, "Premium over today's price", Percent, "default: 30%, a round figure for a change of control", 0.30);
        let offer = self.formula("OfferPrice", None, "Price per share", PerShare, "", price * (1.0 + Expr::from(premium)));
        let count = self.shares_at(offer);
        let count = self.formula("OfferShares", None, "Shares bought", Shares, "outstanding, unvested awards and in-the-money options, at the price offered", count);
        let equity = self.formula("OfferEquity", None, "Purchase of shares", Money, "", offer * count);
        let revolver = self.find("Revolver", &close).map_or(Expr::Num(0.0), Expr::from);
        let preferred = self.cells.get("Preferred").map_or(Expr::Num(0.0), |&c| c.into());
        let owed = self.debt(&close).unwrap_or(cap.debt.into());
        let old_debt = self.formula("Refinanced", None, "Old debt repaid", Money, &format!("borrowings and any preferred stock at closing, {when}; finance leases stay"), owed + revolver + preferred);

        // Debt, sized on profit in the year up to closing.
        let base = max(profit, 0.0);
        let turns = "times EBITDA of the year to closing. default: a common shape for a large buyout, not a quote from lenders";
        let size = |w: &mut Self, key: &str, label: &str, x: f64| w.input(key, None, label, Multiple, turns, x);
        let (term, note, pik) = (size(self, "TermTurns", "Term loan", 3.5), size(self, "NoteTurns", "Senior notes", 1.5), size(self, "PikTurns", "Pay-in-kind notes", 0.5));
        let limit = self.input("RevolverTurns", None, "Revolver limit", Multiple, "times EBITDA; undrawn at closing", 1.0);
        let table = self.market.spreads.clone();
        let rated = |w: &mut Self, key: &str, label: &str, rating: &str| {
            let found = table.as_ref().and_then(|t| Some((t, t.value.rows.iter().find(|r| r.1.ends_with(rating))?.2)));
            let note = match found {
                Some((t, _)) => format!("spread for a {} rating, {}; a lender may ask for more or less", rating.trim_start_matches('/'), dated(&t.source, t.as_of, t.stale)),
                None => "no source available; type a value".into(),
            };
            w.input(key, None, label, Percent, &note, found.map_or(f64::NAN, |f| f.1))
        };
        let term_spread = rated(self, "TermSpread", "Term loan & revolver spread", "/B+");
        let note_spread = rated(self, "NoteSpread", "Senior notes spread", "/B-");
        let pik_spread = rated(self, "PikSpread", "Pay-in-kind notes spread", "/CCC");
        self.input("FundingBasis", None, "Funding basis over Treasury", Percent, "additive annual spread to the Treasury forward before the floor", 0.);
        let floor = self.input("RateFloor", None, "Floor under the base rate", Percent, "default: 0.5%", 0.005);
        let note_rate = self.formula("NoteRate", None, "Senior notes rate", Percent, "fixed: 10-year Treasury yield plus spread", cap.risk_free + note_spread);
        let pik_rate = self.formula("PikRate", None, "Pay-in-kind rate", Percent, "fixed, and added to the balance instead of paid", cap.risk_free + pik_spread);
        let amortize = self.input("Amortize", None, "Term loan repaid yearly", Percent, "share of the original loan. default: 1%", 0.01);
        let sweep = self.input("Sweep", None, "Spare cash that repays the loan", Percent, "default: all of it", 1.0);
        let undrawn = self.input("RevolverFee", None, "Fee on the undrawn revolver", Percent, "default: 0.5%", 0.005);
        let debt_fee = self.input("DebtFee", None, "Financing fees", Percent, "of new debt. default: 2%", 0.02);
        let fee_years = self.input("FeeYears", None, "Years to write off financing fees", Number, "default: seven, the life of a term loan; at least one", 7.0);
        let interest_limit = self.input("InterestLimit", None, "Interest deductible, of EBITDA", Percent, "plus interest earned. default: 30%, section 163(j) as it applies to years from 2025", 0.30);
        let advice = self.input("AdviceFee", None, "Advisory & other fees", Percent, "of the price paid for the shares; expensed at closing. default: 1%", 0.01);

        // Sources and uses.
        let loan0 = self.formula("TermLoan", Some(&close), "Term loan", Money, "no answer below nothing", if_gt(0.0, term, f64::NAN, term * base.clone()));
        let notes = self.formula("SeniorNotes", None, "Senior notes", Money, "repaid at the sale", note * base.clone());
        let pik0 = self.formula("PikNotes", Some(&close), "Pay-in-kind notes", Money, "", pik * base.clone());
        let commitment = self.formula("RevolverLimit", None, "Revolver size", Money, "", limit * base);
        let raised = self.formula("NewDebt", None, "New debt", Money, "", sum([loan0.into(), notes.into(), pik0.into()]));
        let min_cash = self.cells["MinimumCash"];
        let on_hand = self.or_zero(Line::Cash, &close) + self.or_zero(Line::ShortInvestments, &close);
        let own_cash = self.formula("CashFromBalance", None, "The company's own cash", Money, &format!("cash and short-term investments at closing, above the minimum of {}", if k == 0 { "the last balance sheet" } else { "the forecast" }), on_hand.clone() - min_cash);
        let fees = self.formula("FinancingFees", None, "Financing fees paid", Money, "", debt_fee * raised);
        let advice_paid = self.formula("AdvicePaid", None, "Advisory fees paid", Money, "", advice * equity);
        let uses = self.formula("UsesTotal", None, "Total uses", Money, "", sum([equity, old_debt, fees, advice_paid].map(Expr::from)));
        let sponsor = self.formula("SponsorEquity", None, "Sponsor's equity", Money, "whatever debt and the company's own cash do not cover", uses - raised - own_cash);
        self.formula("SourcesTotal", None, "Total sources", Money, "", sum([loan0, notes, pik0, own_cash, sponsor].map(Expr::from)));

        // What stays outside the deal's debt: investments kept, leases and outside owners.
        let bs = self.label(self.balance);
        let leases = self.opening_debt(&bs).map_or(Expr::Num(0.0), |d| cap.debt - d);
        let kept = if self.s.operating_income_has_affiliates() { Expr::Num(0.0) } else { self.or_zero(Line::LongInvestments, &close) };
        let kept = self.formula("KeptAssets", None, "Investments kept, less leases", Money, "long-term investments at book value, less finance leases", kept - leases);
        let market_ev = self.cells["MarketEnterprise"];
        let book = sum([Line::MinorityEquity, Line::TemporaryEquity].iter().filter_map(|&l| self.opening(l, &bs).map(Expr::from)));
        let share = Expr::from(plan.minority);
        let outside_now = max(self.cells["MarketCap"] * share.clone() / (1.0 - share), book);
        let outside = self.formula("OutsideFraction", None, "Outside owners' share of the business", Percent, "minority and redeemable interests over enterprise value, at market; assumed to stay the same share", outside_now / market_ev);
        let outside0 = self.formula("OutsideAtClose", None, "Outside owners at closing", Money, "", outside * market_ev);
        let entry = self.formula("EntryEnterprise", None, "Enterprise value paid", Money, "", equity + old_debt + outside0 - on_hand.clone() - kept);
        let entry_multiple = self.formula("EntryMultiple", None, "Multiple paid", Multiple, "enterprise value over EBITDA of the year to closing", if_gt(profit, 0.0, entry / profit, f64::NAN));
        let exit_multiple = self.cells["ExitMultiple"];

        // Balance sheet at closing. What is paid beyond the net assets taken over is goodwill.
        let outside_book = self.or_zero(Line::MinorityEquity, &close) + self.or_zero(Line::TemporaryEquity, &close);
        let kept_net = self.assets_kept(&close);
        let kept_net = self.formula("BuyoutAssets", Some(&close), "Net assets, before goodwill", Money, "operating, fixed and other long-term assets less operating liabilities", kept_net);
        let goodwill = self.formula("BuyoutGoodwill", None, "Goodwill", Money, "paid beyond the net assets taken over; no value is put on brands or other intangibles", equity + old_debt + outside_book.clone() - on_hand - kept_net);
        self.formula("BuyoutCash", Some(&close), "Cash", Money, "", min_cash);
        self.given("BuyoutRevolver", Some(&close), "Revolver", Money, "undrawn at closing", 0.0);
        self.formula("BuyoutFees", Some(&close), "Financing fees not yet written off", Money, "", fees);
        self.formula("BuyoutEquity", Some(&close), "Shareholders' equity", Money, "sponsor's equity, less the advisory fees expensed", sponsor - advice_paid);

        let years_to_close = ((self.year_end_after(k) - self.price_date).num_days() as f64 / 365.0).max(0.0);
        let curve = self.market.curve.clone();
        self.given("HeldYears", Some(&close), "Years since closing", Number, "", 0.0);
        let mut open = close.clone();
        for (i, p) in columns.iter().enumerate() {
            let here = Some(p.as_str());
            if i > 0 {
                let before = self.find("HeldYears", &open).unwrap();
                self.formula("HeldYears", here, "Years since closing", Number, "", before + 1.0);
                self.held_year(p, &open, &Terms {
                    curve_from: years_to_close + i as f64 - 1.0,
                    curve: curve.as_ref(),
                    final_year: &final_year,
                    floor, term_spread, note_rate, pik_rate, amortize, sweep, undrawn, commitment, notes, loan0, fees, fee_years, interest_limit, min_cash,
                });
            }
            // Totals, checks and what a sale at this year end would return.
            let g = |w: &Self, key: &str| w.find(key, p).unwrap();
            let (cash, drawn, loan, pik) = (g(self, "BuyoutCash"), g(self, "BuyoutRevolver"), g(self, "TermLoan"), g(self, "PikNotes"));
            let debt = self.formula("BuyoutDebt", here, "Total debt", Money, "revolver, term loan and both notes", sum([drawn, loan, notes, pik].map(Expr::from)));
            let assets = cash + g(self, "BuyoutAssets") + goodwill + g(self, "BuyoutFees");
            let check = assets - debt - outside_book.clone() - g(self, "BuyoutEquity");
            self.formula("BuyoutCheck", here, "Assets less claims", Money, "zero when the balance sheet balances", check);
            let ebitda = g(self, "BuyoutEbitda");
            self.formula("DebtLeverage", here, "Debt ÷ EBITDA", Multiple, "", if_gt(ebitda, 0.0, debt / ebitda, f64::NAN));
            open = p.clone();
            if i == 0 {
                let cushion = self.input("CovenantCushion", None, "Leverage covenant, above opening", Percent, "how far debt ÷ EBITDA may rise above its level at closing. default: 35%", 0.35);
                let opening = self.find("DebtLeverage", p).unwrap();
                self.formula("LeverageCovenant", None, "Highest debt ÷ EBITDA allowed", Multiple, "", opening * (1.0 + Expr::from(cushion)));
                self.input("CoverageCovenant", None, "Lowest EBITDA ÷ interest allowed", Multiple, "cash interest only. default: 1.5", 1.5);
                continue;
            }
            let (most, least) = (self.cells["LeverageCovenant"], self.cells["CoverageCovenant"]);
            let interest = g(self, "BuyoutInterest");
            self.formula("BuyoutCoverage", here, "EBITDA ÷ cash interest", Multiple, "", if_gt(interest, 0.0, ebitda / interest, f64::NAN));
            let gone = self.formula("RoomWithoutProfit", here, "Leverage covenant, room without EBITDA", Percent, "broken by any debt at all, and safe without", if_gt(debt, 0.0, -1.0, 1.0));
            self.formula("LeverageRoom", here, "Leverage covenant, room", Percent, "how far EBITDA could fall before the covenant breaks; negative when it is broken", if_gt(ebitda, 0.0, 1.0 - debt / most / ebitda, gone));
            self.formula("CoverageRoom", here, "Interest covenant, room", Percent, "how far EBITDA could fall before the covenant breaks; negative when it is broken", if_gt(ebitda, 0.0, 1.0 - interest * least / ebitda, -1.0));
            self.formula("FundingGap", here, "Need beyond the revolver", Money, "zero unless the revolver would have to exceed its limit", g(self,"RequiredRevolver") - drawn);
            for (key,room) in [("CoverageBreach","CoverageRoom"),("LeverageBreach","LeverageRoom")] {
                self.formula(key,here,key,Number,"one indicates a breach",if_gt(0.,g(self,room),1.,0.));
            }

            let sale = self.formula("ExitEnterpriseAt", here, "Enterprise value at a sale", Money, "today's market multiple, without the premium, so that overpaying is not rewarded", exit_multiple * ebitda);
            let worth = self.formula("ExitEquity", here, "Equity at a sale", Money, "after debt and outside owners", sale * (1.0 - Expr::from(outside)) - debt + cash + kept);
            let times = self.formula("Moic", here, "Money multiple", Multiple, "an error when the sponsor puts in nothing", if_gt(sponsor, 0.0, max(worth, 0.0) / sponsor, f64::NAN));
            let prior = self.find("FundingToDate",&columns[i-1]).map_or(Expr::Num(0.),Expr::from);
            let gap = self.formula("FundingToDate",here,"Peak shortfall to date",Money,"any shortfall makes returns conditional",max(prior,g(self,"FundingGap")));
            self.formula("Irr", here, "Yearly return if funded", Percent, "unavailable after a funding shortfall", if_gt(gap,0.,f64::NAN,pow(times, 1.0 / Expr::from(g(self, "HeldYears"))) - 1.0));
        }

        // Keep the date of a covenant event separate from a cash shortfall.
        for (prefix, key) in [("Leverage", "LeverageRoom"), ("Coverage", "CoverageRoom"), ("Funding", "FundingGap")] {
            let mut first = Expr::Num(0.);
            let mut worst = None;
            for p in columns.iter().skip(1).rev() {
                let value = self.find(key, p).unwrap();
                let year = self.find("HeldYears", p).unwrap();
                let hit = if key == "FundingGap" { Expr::from(value) } else { -value };
                let earliest =
                    self.formula(&format!("{prefix}Event"), Some(p), "Next breach, hold year", Number, "zero if no breach", if_gt(hit, 0., year, first));
                first = earliest.into();
                let extreme = match worst {
                    None => Expr::from(value),
                    Some(old) if key == "FundingGap" => max(value, old),
                    Some(old) => min(value, old),
                };
                worst = Some(self.formula(
                    &format!("{prefix}Extreme"),
                    Some(p),
                    "Worst through exit",
                    if key == "FundingGap" { Money } else { Percent },
                    "",
                    extreme,
                ));
            }
            self.formula(
                &format!("First{prefix}Breach"),
                None,
                &format!("First {prefix} breach, hold year"),
                Number,
                "0 means none, 1 is the first full year after closing",
                first,
            );
            if key != "FundingGap" {
                self.formula(&format!("Worst{prefix}Room"), None, &format!("Worst {prefix} cushion"), Percent, "negative means breach", worst.unwrap());
            }
        }
        // The return and where it comes from.
        let end = columns.last().unwrap().clone();
        let at_end = |w: &Self, key: &str| w.find(key, &end).unwrap();
        let (worth, sold) = (at_end(self, "ExitEquity"), at_end(self, "ExitEnterpriseAt"));
        let short =
            self.formula("FundingShortfall", None, "Peak funding shortfall", Money, "peak shortfall against minimum cash", at_end(self, "FundingToDate"));
        let irr = if_gt(short, 0., f64::NAN, at_end(self, "Irr"));
        self.formula("SponsorIrr", None, "Sponsor's yearly return", Percent, &format!("bought {when}, sold {hold} years later"), irr);
        let times = at_end(self, "Moic");
        self.formula("SponsorMultiple", None, "Money multiple", Multiple, "", times);
        self.formula("BuyoutGain", None, "Gain", Money, "", worth - sponsor);
        let profit_end = at_end(self, "BuyoutEbitda");
        self.formula("FromGrowth", None, "from EBITDA growth", Money, "at the multiple paid", (profit_end - profit) * entry_multiple);
        self.formula("FromMultiple", None, "from the change in multiple", Money, "the sale is at today's market multiple, so a premium paid is lost here", (exit_multiple - entry_multiple) * profit_end);
        let (debt_end, cash_end) = (at_end(self, "BuyoutDebt"), at_end(self, "BuyoutCash"));
        self.formula("FromDebt", None, "from repaying debt", Money, "fall in debt less cash", (raised - min_cash) - (debt_end - cash_end));
        self.formula("FromFees", None, "lost to fees", Money, "", -(fees + advice_paid));
        self.formula("FromOutside", None, "to outside owners", Money, "", outside0 - outside * sold);

        // Nothing after closing depends on the price, so the highest price for a return has a closed form.
        let want = self.input("TargetIrr", None, "Return the sponsor wants", Percent, "default: 20%, a customary hurdle", 0.20);
        let (_, options) = self.awards();
        let points = self.given("ReturnStep", None, "Points either way, for the range", Percent, "how much lower and higher the return is for the ends of the range", 0.05);
        let held = at_end(self, "HeldYears");
        let wanted = 1.0 + Expr::from(want);
        for (key, wanted, label) in [("MaxPrice", wanted.clone(), "Highest price for that return"), ("MaxPriceHigh", wanted.clone() - points, "Highest price for a lower return"), ("MaxPriceLow", wanted + points, "Highest price for a higher return")] {
            let put_in = worth * pow(wanted, -held);
            let pay = (put_in + raised + own_cash - old_debt - fees) / (1.0 + Expr::from(advice));
            let pay = self.formula(
                &format!("{key}Equity"),
                None,
                &format!("{label}, all shares"),
                Money,
                "what the sponsor could put in, plus debt and cash, less old debt and fees; an error when a sale leaves nothing for the sponsor",
                if_gt(short, 0., f64::NAN, pay),
            );
            let plain = self.formula(
                &format!("{key}Plain"),
                None,
                "Before option exercise",
                PerShare,
                "fully funded",
                pay / sum([Some(self.cells["BasicShares"]), self.awards().0].into_iter().flatten().map(Expr::from)),
            );
            let e = match options {
                None => Expr::from(plain),
                Some((n, strike)) => {
                    let all = sum([Some(self.cells["BasicShares"]), self.awards().0, Some(n)].into_iter().flatten().map(Expr::from));
                    // Exercised options bring in their strike. They count only when that makes a share dearer to buy.
                    min(plain, (pay + n * strike) / all)
                }
            };
            self.formula(
                key,
                None,
                label,
                PerShare,
                "sale value discounted at that return, plus debt raised; solved exactly. An error when no price is low enough",
                if_gt(min(pay, worth), 0.0, e, f64::NAN),
            );
        }
        columns
    }

    /// One year under the sponsor: interest, tax, cash and debt.
    fn held_year(&mut self, p: &str, open: &str, t: &Terms) {
        use Unit::*;
        let here = Some(p);
        let was = |w: &Self, key: &str| w.find(key, open).unwrap();
        let now = |w: &Self, key: &str| w.find(key, p).unwrap();
        // A year beyond the forecast keeps the last year's rates.
        let kept = |w: &Self, key: &str| w.find(key, p).or_else(|| w.find(key, t.final_year)).unwrap();

        let base = t.curve.and_then(|c| {
            let (a, b) = (t.curve_from, t.curve_from + 1.0);
            Some(c.value.discount(a)? / c.value.discount(b)? - 1.)
        });
        let note = t.curve.map_or("no source available; type a value".into(), |c| {
            format!("one-year proxy bootstrapped from semiannual par yields, {}. Apply funding basis separately", dated(&c.source, c.as_of, c.stale))
        });
        let base = self.input("Sofr", here, "Base rate", Percent, &note, base.unwrap_or(f64::NAN));
        let rate = self.formula(
            "TermRate",
            here,
            "Term loan & revolver rate",
            Percent,
            "base rate, or its floor, plus spread",
            max(base + self.cells["FundingBasis"], t.floor) + t.term_spread,
        );

        let interest = self.tear("BuyoutInterest", here, "Cash interest", Money, "on balances over the year, with the fee on the undrawn revolver; solved together with cash");
        let earned = self.tear("BuyoutEarned", here, "Interest earned", Money, "on cash over the year; solved together with it");
        let pik0 = was(self, "PikNotes");
        let accrued = self.formula("PikInterest", here, "Pay-in-kind interest", Money, "added to the notes", pik0 * t.pik_rate);
        let (ebitda, wear, other, paid_out) = (now(self, "BuyoutEbitda"), now(self, "BuyoutDepreciation"), now(self, "BuyoutOther"), now(self, "BuyoutPaidOut"));
        let write_off = self.formula("FeesWrittenOff", here, "Financing fees written off", Money, "in equal parts, until nothing is left", min(t.fees / max(t.fee_years, 1.0), was(self, "BuyoutFees")));

        // Interest is deductible up to a share of EBITDA plus interest earned; the rest waits.
        let (key, label) = ("InterestCarried", "Interest carried forward for tax");
        let waiting = match (self.find(key, open), self.find("InterestAllowed", open)) {
            (Some(c), Some(a)) => {
                let left = c + was(self, "BuyoutInterest") + was(self, "PikInterest") - a;
                self.formula(key, here, label, Money, "above the limit in earlier years", left)
            }
            _ => self.given(key, here, label, Money, "none in the first year", 0.0),
        };
        let allowed = self.formula("InterestAllowed", here, "Interest deducted for tax", Money, "at most the limit on EBITDA, plus interest earned", min(waiting + interest + accrued, t.interest_limit * max(ebitda, 0.0) + earned));
        let taxable = self.formula("BuyoutTaxable", here, "Taxable profit", Money, "", ebitda - wear + earned + other - write_off - allowed);
        let (key, label, note) = ("BuyoutLosses", "Tax losses brought forward", "made under the sponsor; older ones are not used, because the law restricts them after a sale");
        let losses = match (self.find(key, open), self.find("BuyoutLossesUsed", open)) {
            (Some(l), Some(u)) => {
                let left = l - u + max(-was(self, "BuyoutTaxable"), 0.0);
                self.formula(key, here, label, Money, note, left)
            }
            _ => self.given(key, here, label, Money, note, 0.0),
        };
        let used = self.formula("BuyoutLossesUsed", here, "Tax losses used", Money, "within the limit on taxable profit", min(losses, self.cells["LossLimit"] * max(taxable, 0.0)));
        let tax_rate = kept(self, "TaxRate");
        let tax = self.formula("BuyoutTax", here, "Tax", Money, "", tax_rate * (max(taxable, 0.0) - used));
        let net = self.formula("BuyoutNet", here, "Net income", Money, "after interest, fees written off, tax and outside owners", sum([ebitda.into(), -wear, earned.into(), other.into(), -write_off, -interest, -accrued, -tax, -paid_out]));

        // Cash first covers the minimum, then the revolver, then the term loan.
        let (capex, working) = (now(self, "BuyoutCapex"), now(self, "BuyoutWorking"));
        let flow = self.formula("BuyoutFlow", here, "Cash flow for debt", Money, "after interest, tax, capital expenditure and outside owners; stock compensation counts as paid in cash", sum([ebitda.into(), earned.into(), other.into(), -interest, -tax, -paid_out, capex.into(), working.into()]));
        let (cash0, drawn0, loan0) = (was(self, "BuyoutCash"), was(self, "BuyoutRevolver"), was(self, "TermLoan"));
        let due = self.formula("LoanDue", here, "Term loan, scheduled", Money, "", min(t.amortize * t.loan0, loan0));
        let spare = self.formula("SpareCash", here, "Cash above the minimum", Money, "before the revolver and extra repayment", cash0 + flow - due - t.min_cash);
        let required = self.formula("RequiredRevolver",here,"Required revolver",Money,"before applying facility limit",max(drawn0-spare,0.));
        let drawn = self.formula("BuyoutRevolver",here,"Revolver",Money,"limited to the committed facility",min(required,t.commitment));
        let extra = self.formula("LoanSwept", here, "Term loan, from spare cash", Money, "", min(t.sweep * max(spare - drawn0, 0.0), loan0 - due));
        let loan = self.formula("TermLoan", here, "Term loan", Money, "", loan0 - due - extra);
        let cash = self.formula("BuyoutCash", here, "Cash", Money, "", cash0 + flow - due + drawn - drawn0 - extra);
        self.formula("PikNotes", here, "Pay-in-kind notes", Money, "", pik0 + accrued);

        let switch = self.cells["AverageInterest"];
        let line = self.formula("LineUsed", here, "Revolver over the year", Money, "", over_the_year(drawn0.into(), drawn.into(), switch));
        self.b.define(interest, rate * (over_the_year(loan0.into(), loan.into(), switch) + line) + t.note_rate * t.notes + t.undrawn * max(t.commitment - line, 0.0));
        let earn = kept(self, "CashYield");
        self.b.define(earned, earn * max(over_the_year(cash0.into(), cash.into(), switch), 0.));

        // Balance sheet.
        let (assets, note) = if self.find("Revenue", p).is_some() {
            (self.assets_kept(p), "from the forecast")
        } else {
            (was(self, "BuyoutAssets") - capex - wear - working, "rolled forward one year beyond the forecast")
        };
        self.formula("BuyoutAssets", here, "Net assets, before goodwill", Money, note, assets);
        let left = was(self, "BuyoutFees");
        self.formula("BuyoutFees", here, "Financing fees not yet written off", Money, "", left - write_off);
        let e0 = was(self, "BuyoutEquity");
        self.formula("BuyoutEquity", here, "Shareholders' equity", Money, "", e0 + net);
    }
}

/// What the lenders agreed to, shared by every year.
struct Terms<'a> {
    curve_from: f64,
    curve: Option<&'a tieout_data::market::Observed<tieout_data::market::Curve>>,
    final_year: &'a str,
    floor: CellId,
    term_spread: CellId,
    note_rate: CellId,
    pik_rate: CellId,
    amortize: CellId,
    sweep: CellId,
    undrawn: CellId,
    commitment: CellId,
    notes: CellId,
    loan0: CellId,
    fees: CellId,
    fee_years: CellId,
    interest_limit: CellId,
    min_cash: CellId,
}
