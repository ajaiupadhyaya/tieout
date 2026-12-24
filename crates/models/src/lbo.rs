//! Leveraged buyout of the company: sources and uses, a debt schedule that sweeps cash,
//! covenants, and the sponsor's return.

use tieout_data::Line;
use tieout_engine::{CellId, Expr, Unit, if_gt, irr, max, min, pow, sum};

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
            ("BuyoutWorking", "WorkingChange", "Working capital & other"),
            ("BuyoutOther", "OtherNonOperating", "Other income"),
            ("BuyoutPaidOut", "MinorityIncome", "Paid to outside owners"),
        ];
        for (i, p) in columns.iter().enumerate() {
            for (key, from, label) in lines {
                // A report since closing has changed more than working capital and investment did:
                // a business bought or sold, a currency that moved. That is the buyer's too.
                let since = plan.rest.as_ref().filter(|r| i == 1 && key == "BuyoutWorking" && r.year == *p);
                let (note, e) = match (self.find(from, p), i) {
                    (Some(_), _) if since.is_some() => {
                        let moved = self.assets_kept(&columns[0]) - self.assets_kept(p);
                        let (capex, worn) = (self.find("Capex", p).expect("the plan has it"), self.find("Depreciation", p).expect("the plan has it"));
                        ("from the forecast, with whatever else the latest report has changed since closing".into(), moved - capex - worn)
                    }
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
        let floor = self.input("RateFloor", None, "Floor under the base rate", Percent, "default: 0.5%", 0.005);
        let note_rate = self.formula("NoteRate", None, "Senior notes rate", Percent, "fixed: 10-year Treasury yield plus spread", cap.risk_free + note_spread);
        let pik_rate = self.formula("PikRate", None, "Pay-in-kind rate", Percent, "fixed, and added to the balance instead of paid", cap.risk_free + pik_spread);
        let amortize = self.input("Amortize", None, "Term loan repaid yearly", Percent, "share of the original loan. default: 1%", 0.01);
        let sweep = self.input("Sweep", None, "Spare cash that repays the loan", Percent, "default: all of it", 1.0);
        let undrawn = self.input("RevolverFee", None, "Fee on the undrawn revolver", Percent, "default: 0.5%", 0.005);
        let debt_fee = self.input("DebtFee", None, "Financing fees", Percent, "of new debt. default: 2%", 0.02);
        let fee_years = self.input("FeeYears", None, "Years to write off financing fees", Number, "default: seven, the life of a term loan; at least one", 7.0);
        let mut off = |key: &str, label: &str, note: &str, x: f64| self.input(key, None, label, Percent, note, x);
        let below = "of what has to be repaid, so 2% means issued at 98. default: none; a point or two is common";
        let discounts = [("TermDiscount", "Term loan, issue discount"), ("NoteDiscount", "Senior notes, issue discount"), ("PikDiscount", "Pay-in-kind notes, issue discount")].map(|(k, l)| off(k, l, below, 0.0));
        let added = "share of the interest that is added to the debt instead of paid, on what is owed when the year begins. default: ";
        off("TermInKind", "Term loan, interest in kind", &format!("{added}none"), 0.0);
        off("NoteInKind", "Senior notes, interest in kind", &format!("{added}none"), 0.0);
        off("PikInKind", "Pay-in-kind notes, in kind", &format!("{added}all of it"), 1.0);
        let rolled = off("RolloverShare", "Managers' part of the equity", "shares they keep instead of selling, as a share of all the equity put in. default: none; 10% to 20% is common", 0.0);
        let pool = off("OptionPool", "Option pool for managers", "their share of whatever the equity earns above what was put in. default: none; 5% to 15% is common", 0.0);
        let interest_limit = self.input("InterestLimit", None, "Interest deductible, of EBITDA", Percent, "plus interest earned. default: 30%, section 163(j) as it applies to years from 2025", 0.30);
        let advice = self.input("AdviceFee", None, "Advisory & other fees", Percent, "of the price paid for the shares; expensed at closing. default: 1%", 0.01);

        // Sources and uses.
        let loan0 = self.formula("TermLoan", Some(&close), "Term loan", Money, "no answer below nothing", if_gt(0.0, term, f64::NAN, term * base.clone()));
        let notes = self.formula("SeniorNotes", Some(&close), "Senior notes", Money, "repaid at the sale", note * base.clone());
        let pik0 = self.formula("PikNotes", Some(&close), "Pay-in-kind notes", Money, "", pik * base.clone());
        let commitment = self.formula("RevolverLimit", None, "Revolver size", Money, "", limit * base);
        let raised = self.formula("NewDebt", None, "New debt", Money, "", sum([loan0.into(), notes.into(), pik0.into()]));
        let min_cash = self.cells["MinimumCash"];
        let on_hand = self.or_zero(Line::Cash, &close) + self.or_zero(Line::ShortInvestments, &close);
        let own_cash = self.formula("CashFromBalance", None, "The company's own cash", Money, &format!("cash and short-term investments at closing, above the minimum of {}", if k == 0 { "the last balance sheet" } else { "the forecast" }), on_hand.clone() - min_cash);
        let fees = self.formula("FinancingFees", None, "Financing fees paid", Money, "", debt_fee * raised);
        let discount = self.formula("IssueDiscount", None, "Issue discount", Money, "what lenders keep back of the amount to be repaid", sum(discounts.iter().zip([loan0, notes, pik0]).map(|(&d, x)| d * x)));
        let advice_paid = self.formula("AdvicePaid", None, "Advisory fees paid", Money, "", advice * equity);
        let uses = self.formula("UsesTotal", None, "Total uses", Money, "", sum([equity, old_debt, fees, discount, advice_paid].map(Expr::from)));
        let needed = self.formula("EquityNeeded", None, "Equity put in", Money, "whatever debt and the company's own cash do not cover", uses - raised - own_cash);
        let keeps = self.formula("RolledEquity", None, "Managers' shares kept", Money, "exchanged for shares of the new owner at the price paid", rolled * needed);
        let sponsor = self.formula("SponsorEquity", None, "Sponsor's equity", Money, "the rest of the equity put in", needed - keeps);
        let part = self.formula("SponsorPart", None, "Sponsor's part of the shares", Percent, "managers who keep shares rank equally with the sponsor", 1.0 - Expr::from(rolled));
        self.formula("SourcesTotal", None, "Total sources", Money, "", sum([loan0, notes, pik0, own_cash, keeps, sponsor].map(Expr::from)));
        self.formula("LoanRaised", Some(&close), "Term loan borrowed so far", Money, "", loan0);
        self.formula("DiscountLeft", Some(&close), "Issue discount not yet written off", Money, "", discount);
        self.given("DividendsToDate", Some(&close), "Dividends paid so far", Money, "", 0.0);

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
        self.formula("BuyoutEquity", Some(&close), "Shareholders' equity", Money, "equity put in, less the advisory fees expensed", needed - advice_paid);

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
                    floor, term_spread, note_rate, pik_rate, amortize, sweep, undrawn, commitment, loan0, fees, discount, debt_fee, term_discount: discounts[0], fee_years, interest_limit, min_cash,
                });
            }
            // Totals, checks and what a sale at this year end would return.
            let g = |w: &Self, key: &str| w.find(key, p).unwrap();
            let (cash, drawn, loan, notes, pik) = (g(self, "BuyoutCash"), g(self, "BuyoutRevolver"), g(self, "TermLoan"), g(self, "SeniorNotes"), g(self, "PikNotes"));
            let debt = self.formula("BuyoutDebt", here, "Total debt", Money, "revolver, term loan and both notes", sum([drawn, loan, notes, pik].map(Expr::from)));
            let assets = cash + g(self, "BuyoutAssets") + goodwill + g(self, "BuyoutFees") + g(self, "DiscountLeft");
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
            let before = self.find("LineOpening", p).unwrap();
            let need = before - self.find("SpareCash", p).unwrap();
            self.formula("FundingGap", here, "Need beyond the revolver", Money, "how far cash falls below the minimum with the revolver full; new money has to come by then", max(need - max(commitment, 0.0), 0.0));

            let sale = self.formula("ExitEnterpriseAt", here, "Enterprise value at a sale", Money, "today's market multiple, without the premium, so that overpaying is not rewarded", exit_multiple * ebitda);
            let worth = self.formula("ExitEquity", here, "Equity at a sale", Money, "after debt and outside owners", sale * (1.0 - Expr::from(outside)) - debt + cash + kept);
            let paid = g(self, "DividendsToDate");
            let gets = self.formula("PoolPaid", here, "Paid to the option pool", Money, "their share of the gain, dividends included; nothing on a loss, and no more than there is", min(pool * max(paid + max(worth, 0.0) - needed, 0.0), max(worth, 0.0)));
            let proceeds = self.formula("SponsorProceeds", here, "Sponsor's part of a sale", Money, "after the option pool, shared with managers who kept shares", (max(worth, 0.0) - gets) * part);
            let times = self.formula("Moic", here, "Money multiple", Multiple, "dividends and the sale over what was put in; an error when the sponsor puts in nothing", if_gt(sponsor, 0.0, (paid * part + proceeds) / sponsor, f64::NAN));
            // What the sponsor pays and gets, a year apart, if the sale is in this one.
            let mut flows = vec![self.formula("SaleFlow0", here, "At closing", Money, "what the sponsor puts in", -sponsor)];
            for (n, y) in (1..).zip(&columns[1..]) {
                let label = if n == 1 { "A year later".to_string() } else { format!("{n} years later") };
                let (key, note) = (format!("SaleFlow{n}"), "the sponsor's dividends, and its part of the sale in the year of the column");
                let dividend = (n <= i).then(|| self.find("SponsorDividend", y).unwrap());
                flows.push(match dividend {
                    None => self.given(&key, here, &label, Money, "sold by then", 0.0),
                    Some(d) if n == i => self.formula(&key, here, &label, Money, note, d + proceeds),
                    Some(d) => self.formula(&key, here, &label, Money, note, d),
                });
            }
            let guess = self.formula("ReturnGuess", here, "Yearly return without dividends", Percent, "were all of it paid at the sale: where the search for the return begins", pow(times, 1.0 / Expr::from(g(self, "HeldYears"))) - 1.0);
            self.formula("Irr", here, "Yearly return if sold", Percent, "on the sponsor's cash flows; everything is lost when nothing comes back", if_gt(times, 0.0, irr(flows, guess), -1.0));
        }

        // The return and where it comes from.
        let end = columns.last().unwrap().clone();
        let at_end = |w: &Self, key: &str| w.find(key, &end).unwrap();
        let (worth, sold) = (at_end(self, "ExitEquity"), at_end(self, "ExitEnterpriseAt"));
        let rate = at_end(self, "Irr");
        self.formula("SponsorIrr", None, "Sponsor's yearly return", Percent, &format!("bought {when}, sold {hold} years later"), rate);
        // What the return takes for granted.
        let worst = |w: &Self, key: &str, pick: fn(Expr, Expr) -> Expr| columns[1..].iter().map(|y| Expr::from(w.find(key, y).unwrap())).reduce(pick).unwrap();
        let (most, tight, thin) = (worst(self, "FundingGap", |a, b| max(a, b)), worst(self, "LeverageRoom", |a, b| min(a, b)), worst(self, "CoverageRoom", |a, b| min(a, b)));
        self.formula("MoneyShort", None, "New money it needs besides", Money, "the most the revolver cannot cover. The return and the highest price hold only if someone puts it in", most);
        self.formula("LeverageWorst", None, "Leverage covenant, least room", Percent, "below zero the covenant is broken; lenders may waive it, at a price", tight);
        self.formula("CoverageWorst", None, "Interest covenant, least room", Percent, "below zero the covenant is broken", thin);
        let times = at_end(self, "Moic");
        self.formula("SponsorMultiple", None, "Money multiple", Multiple, "", times);
        let paid = at_end(self, "DividendsToDate");
        let gain = self.formula("BuyoutGain", None, "Gain of all shareholders", Money, "the sale and any dividends, less the equity put in", worth + paid - needed);
        let profit_end = at_end(self, "BuyoutEbitda");
        self.formula("FromGrowth", None, "from EBITDA growth", Money, "at the multiple paid", (profit_end - profit) * entry_multiple);
        self.formula("FromMultiple", None, "from the change in multiple", Money, "the sale is at today's market multiple, so a premium paid is lost here", (exit_multiple - entry_multiple) * profit_end);
        let more = self.formula("RecapTotal", None, "Borrowed to pay dividends", Money, "", at_end(self, "LoanRaised") - loan0);
        let (debt_end, cash_end) = (at_end(self, "BuyoutDebt"), at_end(self, "BuyoutCash"));
        self.formula("FromDebt", None, "from repaying debt", Money, "fall in debt less cash, leaving out debt that paid a dividend", (raised + more - min_cash) - (debt_end - cash_end));
        self.formula("FromFees", None, "lost to fees and discounts", Money, "", -(fees + discount + advice_paid) - (more - paid));
        self.formula("FromOutside", None, "to outside owners", Money, "", outside0 - outside * sold);
        let gets = at_end(self, "PoolPaid");
        let shared = self.formula("GainToManagers", None, "Managers' part of it", Money, "their options, and the gain on shares they kept", -(gets + rolled * (gain - gets)));
        self.formula("SponsorGain", None, "Sponsor's gain", Money, "", gain + shared);

        // Nothing after closing depends on the price, so the highest price for a return has a closed form.
        let want = self.input("TargetIrr", None, "Return the sponsor wants", Percent, "default: 20%, a customary hurdle", 0.20);
        let (_, options) = self.awards();
        let points = self.given("ReturnStep", None, "Points either way, for the range", Percent, "how much lower and higher the return is for the ends of the range", 0.05);
        let held = at_end(self, "HeldYears");
        let wanted = 1.0 + Expr::from(want);
        for (key, wanted, label) in [("MaxPrice", wanted.clone(), "Highest price for that return"), ("MaxPriceHigh", wanted.clone() - points, "Highest price for a lower return"), ("MaxPriceLow", wanted + points, "Highest price for a higher return")] {
            let after = |what: &str| format!("{}, {what}", label.replacen("Highest price for", "To earn", 1));
            let growth = self.formula(&format!("{key}Growth"), None, &after("growth a year"), Number, "one plus the return", wanted);
            let grown = self.formula(&format!("{key}Grown"), None, &after("growth to the sale"), Number, "", pow(growth, held));
            // Each dividend, grown from the year it is paid to the sale.
            let dividends = columns[2..].iter().fold(Expr::from(self.find("RecapDividend", &columns[1]).unwrap()), |sum, y| sum * growth + self.find("RecapDividend", y).unwrap());
            let dividends = self.formula(&format!("{key}Dividends"), None, &after("dividends by then"), Money, "each grown at that return until the sale", dividends);
            // Above a return of nothing there is a gain, and the pool takes its share of it: that is on both sides of the
            // equation, and solved here. If the pool takes all of the sale, only the dividends are left.
            let shared = (dividends + (1.0 - Expr::from(pool)) * max(worth, 0.0) - pool * paid) / (grown - pool);
            let put_in = max(dividends / grown, if_gt(growth, 1.0, shared, (dividends + max(worth, 0.0)) / grown));
            let put_in = self.formula(&format!("{key}Invested"), None, &after("equity put in"), Money, "all of it, managers' shares included", put_in);
            let pay = (put_in + raised + own_cash - old_debt - fees - discount) / (1.0 + Expr::from(advice));
            let pay = self.formula(&format!("{key}Equity"), None, &format!("{label}, all shares"), Money, "what the sponsor could put in, plus debt and cash, less old debt, fees and discount; an error when a sale leaves nothing for the sponsor", if_gt(put_in, 0.0, pay, f64::NAN));
            let plain = pay / sum([Some(self.cells["BasicShares"]), self.awards().0].into_iter().flatten().map(Expr::from));
            let e = match options {
                None => plain,
                Some((n, strike)) => {
                    let all = sum([Some(self.cells["BasicShares"]), self.awards().0, Some(n)].into_iter().flatten().map(Expr::from));
                    // Exercised options bring in their strike. They count only when that makes a share dearer to buy.
                    min(plain, (pay + n * strike) / all)
                }
            };
            self.formula(key, None, label, PerShare, "sale value discounted at that return, plus debt raised; solved exactly. An error when no price is low enough", if_gt(pay, 0.0, e, f64::NAN));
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

        let base = t.curve.map(|c| {
            let (a, b) = (t.curve_from, t.curve_from + 1.0);
            (1.0 + c.value.at(b)).powf(b) / (1.0 + c.value.at(a)).powf(a) - 1.0
        });
        let note = t.curve.map_or("no source available; type a value".into(), |c| format!("one-year forward rate read from {}; an approximation, because no free SOFR forward curve exists", dated(&c.source, c.as_of, c.stale)));
        let base = self.input("Sofr", here, "Base rate", Percent, &note, base.unwrap_or(f64::NAN));
        let rate = self.formula("TermRate", here, "Term loan & revolver rate", Percent, "base rate, or its floor, plus spread", max(base, t.floor) + t.term_spread);

        let interest = self.tear("BuyoutInterest", here, "Cash interest", Money, "on balances over the year, with the fee on the undrawn revolver; solved together with cash");
        let earned = self.tear("BuyoutEarned", here, "Interest earned", Money, "on cash over the year; solved together with it");
        // Every tranche opens where it closed. Interest in kind is on that balance, and joins it.
        let opens = |w: &mut Self, key: &str, from: &str, label: &str| {
            let c = was(w, from);
            w.formula(key, here, label, Money, "as the year before closed", c)
        };
        let drawn0 = opens(self, "LineOpening", "BuyoutRevolver", "Revolver, opening");
        let loan0 = opens(self, "LoanOpening", "TermLoan", "Term loan, opening");
        let notes0 = opens(self, "NotesOpening", "SeniorNotes", "Senior notes, opening");
        let pik0 = opens(self, "PikOpening", "PikNotes", "Pay-in-kind notes, opening");
        let [loan_kind, note_kind, pik_kind] = ["TermInKind", "NoteInKind", "PikInKind"].map(|k| self.cells[k]);
        let loan_added = self.formula("LoanInKind", here, "Term loan, interest added", Money, "", loan_kind * rate * loan0);
        let notes_added = self.formula("NotesInKind", here, "Senior notes, interest added", Money, "", note_kind * t.note_rate * notes0);
        let pik_added = self.formula("PikInterest", here, "Pay-in-kind notes, interest added", Money, "", pik_kind * t.pik_rate * pik0);
        let accrued = self.formula("InterestInKind", here, "Interest in kind", Money, "added to the debt instead of paid", sum([loan_added, notes_added, pik_added].map(Expr::from)));
        let (ebitda, wear, other, paid_out) = (now(self, "BuyoutEbitda"), now(self, "BuyoutDepreciation"), now(self, "BuyoutOther"), now(self, "BuyoutPaidOut"));
        let so_far = was(self, "LoanRaised") - t.loan0;
        let write_off = self.formula("FeesWrittenOff", here, "Financing fees written off", Money, "in equal parts, until nothing is left", min((t.fees + t.debt_fee * so_far.clone()) / max(t.fee_years, 1.0), was(self, "BuyoutFees")));
        let discount_off = self.formula("DiscountWrittenOff", here, "Issue discount written off", Money, "as the fees are, but it counts as interest", min((t.discount + t.term_discount * so_far) / max(t.fee_years, 1.0), was(self, "DiscountLeft")));

        // Interest is deductible up to a share of EBITDA plus interest earned; the rest waits.
        let (key, label) = ("InterestCarried", "Interest carried forward for tax");
        let waiting = match (self.find(key, open), self.find("InterestAllowed", open)) {
            (Some(c), Some(a)) => {
                let left = c + was(self, "BuyoutInterest") + was(self, "InterestInKind") + was(self, "DiscountWrittenOff") - a;
                self.formula(key, here, label, Money, "above the limit in earlier years", left)
            }
            _ => self.given(key, here, label, Money, "none in the first year", 0.0),
        };
        let allowed = self.formula("InterestAllowed", here, "Interest deducted for tax", Money, "at most the limit on EBITDA, plus interest earned", min(waiting + interest + accrued + discount_off, t.interest_limit * max(ebitda, 0.0) + earned));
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
        let net = self.formula("BuyoutNet", here, "Net income", Money, "after interest, fees and discount written off, tax and outside owners", sum([ebitda.into(), -wear, earned.into(), other.into(), -write_off, -discount_off, -interest, -accrued, -tax, -paid_out]));

        // Cash first covers the minimum, then the revolver, then the term loan.
        let (capex, working) = (now(self, "BuyoutCapex"), now(self, "BuyoutWorking"));
        let flow = self.formula("BuyoutFlow", here, "Cash flow for debt", Money, "after interest, tax, capital expenditure and outside owners; stock compensation counts as paid in cash", sum([ebitda.into(), earned.into(), other.into(), -interest, -tax, -paid_out, capex.into(), working.into()]));
        let cash0 = was(self, "BuyoutCash");
        let due = self.formula("LoanDue", here, "Term loan, repaid on schedule", Money, "a share of all that was borrowed", min(t.amortize * was(self, "LoanRaised"), loan0));
        let spare = self.formula("SpareCash", here, "Cash above the minimum", Money, "before the revolver and extra repayment", cash0 + flow - due - t.min_cash);
        let drawn = self.formula("BuyoutRevolver", here, "Revolver", Money, "drawn when cash would fall below the minimum, up to its size", min(max(drawn0 - spare, 0.0), max(t.commitment, 0.0)));
        self.formula("LineDrawn", here, "Revolver, drawn or repaid", Money, "", drawn - drawn0);
        let extra = self.formula("LoanSwept", here, "Term loan, repaid from spare cash", Money, "", min(t.sweep * max(spare - drawn0, 0.0), loan0 + loan_added - due));

        // New debt that pays a dividend, on the last day of the year.
        let turns = self.input("RecapTurns", here, "Borrowed to pay a dividend", Multiple, "times EBITDA of the year, as more term loan at its end. default: none", 0.0);
        let recap = self.formula("RecapLoan", here, "Term loan, new for a dividend", Money, "no answer below nothing", if_gt(0.0, turns, f64::NAN, turns * max(ebitda, 0.0)));
        let recap_fees = self.formula("RecapFees", here, "Fees on the new loan", Money, "", t.debt_fee * recap);
        let recap_discount = self.formula("RecapDiscount", here, "Discount on the new loan", Money, "", t.term_discount * recap);
        let dividend = self.formula("RecapDividend", here, "Dividend paid", Money, "all the new loan brings in", recap - recap_fees - recap_discount);
        let raised = was(self, "LoanRaised");
        self.formula("LoanRaised", here, "Term loan borrowed so far", Money, "", raised + recap);
        let paid = was(self, "DividendsToDate");
        self.formula("DividendsToDate", here, "Dividends paid so far", Money, "", paid + dividend);
        let part = self.cells["SponsorPart"];
        self.formula("SponsorDividend", here, "Sponsor's part of the dividend", Money, "", dividend * part);

        let loan = self.formula("TermLoan", here, "Term loan", Money, "", loan0 + loan_added - due - extra + recap);
        let cash = self.formula("BuyoutCash", here, "Cash", Money, "", cash0 + flow - due + drawn - drawn0 - extra);
        self.formula("SeniorNotes", here, "Senior notes", Money, "", notes0 + notes_added);
        self.formula("PikNotes", here, "Pay-in-kind notes", Money, "", pik0 + pik_added);

        let switch = self.cells["AverageInterest"];
        let line = self.formula("LineUsed", here, "Revolver over the year", Money, "", over_the_year(drawn0.into(), drawn.into(), switch));
        // The new loan comes on the last day, so it costs nothing until the next year.
        let paid_in_cash = |kind: CellId| 1.0 - Expr::from(kind);
        let on_loan = self.formula("LoanInterest", here, "Term loan, interest paid", Money, "on the balance over the year, before any new loan", rate * paid_in_cash(loan_kind) * over_the_year(loan0.into(), loan - recap, switch));
        let on_notes = self.formula("NotesInterest", here, "Both notes, interest paid", Money, "", paid_in_cash(note_kind) * t.note_rate * notes0 + paid_in_cash(pik_kind) * t.pik_rate * pik0);
        let on_line = self.formula("LineInterest", here, "Revolver, interest and fee paid", Money, "the fee is on what is not drawn", rate * line + t.undrawn * max(t.commitment - line, 0.0));
        self.b.define(interest, sum([on_loan, on_notes, on_line].map(Expr::from)));
        let earn = kept(self, "CashYield");
        self.b.define(earned, earn * over_the_year(cash0.into(), cash.into(), switch));

        // Balance sheet.
        let (assets, note) = if self.find("Revenue", p).is_some() {
            (self.assets_kept(p), "from the forecast")
        } else {
            (was(self, "BuyoutAssets") - capex - wear - working, "rolled forward one year beyond the forecast")
        };
        self.formula("BuyoutAssets", here, "Net assets, before goodwill", Money, note, assets);
        let left = was(self, "BuyoutFees");
        self.formula("BuyoutFees", here, "Financing fees not yet written off", Money, "", left - write_off + recap_fees);
        let left = was(self, "DiscountLeft");
        self.formula("DiscountLeft", here, "Issue discount not yet written off", Money, "", left - discount_off + recap_discount);
        let e0 = was(self, "BuyoutEquity");
        self.formula("BuyoutEquity", here, "Shareholders' equity", Money, "", e0 + net - dividend);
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
    loan0: CellId,
    fees: CellId,
    discount: CellId,
    debt_fee: CellId,
    term_discount: CellId,
    fee_years: CellId,
    interest_limit: CellId,
    min_cash: CellId,
}
