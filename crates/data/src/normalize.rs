use std::collections::{BTreeMap, HashMap};

use chrono::{Days, NaiveDate};
use rust_decimal::Decimal;

use crate::facts::{Company, Fact, FactRef, Facts};
use crate::line::{Line, Section};
use crate::market::Split;
use crate::rules::{self, Any, Rule};

/// Which statement layout a company's industry calls for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Template {
    Industrial,
    Bank,
    Insurer,
    Reit,
}

impl Template {
    pub fn from_sic(sic: u32) -> Template {
        match sic {
            6798 => Template::Reit,
            6300..=6411 => Template::Insurer,
            6000..=6299 => Template::Bank,
            _ => Template::Industrial,
        }
    }
    /// Why this company cannot be valued here, if it cannot.
    pub fn unsupported(self) -> Option<&'static str> {
        match self {
            Template::Industrial | Template::Bank => None,
            Template::Insurer => Some("Insurers are not supported"),
            Template::Reit => Some("Real estate investment trusts are not supported"),
        }
    }
}

/// How a value was obtained.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum How {
    /// The preferred tag for this line.
    Reported,
    /// Another tag that means the same thing for this filer.
    Alternate,
    /// Computed from reported figures, as described.
    Derived(String),
    /// Whatever the total contains beyond the named lines.
    Remainder,
}

#[derive(Clone, Debug)]
pub struct Sourced {
    pub value: Decimal,
    pub how: How,
    pub facts: Vec<FactRef>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ColumnKind {
    Annual,
    YearToDate,
    PriorYearToDate,
}

#[derive(Clone, Debug)]
pub struct Column {
    pub label: String,
    pub fiscal_year: i32,
    pub start: NaiveDate,
    pub end: NaiveDate,
    pub kind: ColumnKind,
}

/// Index of a column of [`Statements`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Col(pub usize);

#[derive(Debug)]
pub enum StatementsError {
    NoAnnualReport,
}
impl std::fmt::Display for StatementsError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "SEC has no annual report with figures for this company")
    }
}
impl std::error::Error for StatementsError {}

#[derive(Clone)]
pub struct Statements {
    pub template: Template,
    splits: Vec<Split>,
    columns: Vec<Column>,
    values: HashMap<Line, Vec<Option<Sourced>>>,
    facts: Facts,
}

const WITH_OTHER_INCOME: &str = "contains income from affiliates and other sources";

/// Any of these marks a period as one the company reported on.
const ANCHORS: &[&str] = &["NetIncomeLoss", "ProfitLoss", "IncomeTaxExpenseBenefit"];

impl Statements {
    /// Builds up to `years` annual columns plus the current year to date.
    pub fn from_company(c: &Company, years: usize) -> Result<Statements, StatementsError> {
        let columns = find_columns(&c.facts, years)?;
        let mut s = Statements {
            template: Template::from_sic(c.sic),
            splits: vec![],
            columns,
            values: HashMap::new(),
            facts: c.facts.clone(),
        };
        for &l in Line::ALL {
            let v = s.columns().map(|c| s.resolve(l, c).filter(|_| l.applies(s.is_bank()))).collect();
            s.values.insert(l, v);
        }
        s.one_kind_of_payables();
        if s.is_bank() {
            s.derive_bank();
        }
        s.derive();
        Ok(s)
    }

    /// Puts every share count and per-share figure on today's basis. Filings made before a
    /// split still count old shares, while prices are quoted for new ones.
    pub fn restated(mut self, splits: &[Split]) -> Statements {
        if !self.splits.is_empty() {
            return self;
        }
        self.splits = splits.to_vec();
        for l in [Line::DilutedEps, Line::DilutedShares, Line::SharesOutstanding, Line::OptionsOutstanding, Line::OptionsStrike, Line::UnvestedShares] {
            for i in 0..self.columns.len() {
                let Some(x) = self.values.get_mut(&l).and_then(|v| v[i].take()) else { continue };
                let x = self.on_todays_basis(x, matches!(l, Line::DilutedEps | Line::OptionsStrike));
                self.put(l, Col(i), Some(x));
            }
        }
        self
    }

    fn on_todays_basis(&self, mut x: Sourced, per_share: bool) -> Sourced {
        let Some(filed) = x.facts.iter().map(|f| f.filed).min() else { return x };
        let later: Vec<&Split> = self.splits.iter().filter(|s| s.date > filed).collect();
        let factor: Decimal = later.iter().filter_map(|s| Decimal::from_f64_retain(s.ratio)).product();
        if later.is_empty() || factor.is_zero() {
            return x;
        }
        x.value = if per_share { x.value / factor } else { x.value * factor };
        let names: Vec<String> = later.iter().map(|s| s.to_string()).collect();
        x.how = How::Derived(format!("filed before, and restated for, the {}", names.join(" and the ")));
        x
    }

    /// True when operating income was built from totals that already contain the profit of
    /// affiliates, so that neither that profit nor the stakes may be added again.
    pub fn operating_income_has_affiliates(&self) -> bool {
        matches!(self.get(Line::OperatingIncome, self.last_annual()).map(|x| &x.how), Some(How::Derived(d)) if d.ends_with(WITH_OTHER_INCOME))
    }

    pub fn columns(&self) -> impl DoubleEndedIterator<Item = Col> + use<> {
        (0..self.columns.len()).map(Col)
    }
    pub fn column(&self, c: Col) -> &Column {
        &self.columns[c.0]
    }
    pub fn annual(&self) -> impl DoubleEndedIterator<Item = Col> + '_ {
        self.columns().filter(|c| self.columns[c.0].kind == ColumnKind::Annual)
    }
    pub fn last_annual(&self) -> Col {
        self.annual().next_back().expect("built with at least one year")
    }
    pub fn year_to_date(&self) -> Option<Col> {
        self.columns().find(|c| self.columns[c.0].kind == ColumnKind::YearToDate)
    }
    pub fn prior_year_to_date(&self) -> Option<Col> {
        self.columns().find(|c| self.columns[c.0].kind == ColumnKind::PriorYearToDate)
    }
    /// The column with the most recent balance sheet.
    pub fn latest_balance(&self) -> Col {
        self.year_to_date().unwrap_or_else(|| self.last_annual())
    }
    pub fn get(&self, l: Line, c: Col) -> Option<&Sourced> {
        self.values.get(&l)?[c.0].as_ref()
    }
    pub fn value(&self, l: Line, c: Col) -> Option<Decimal> {
        self.get(l, c).map(|s| s.value)
    }
    pub fn facts(&self) -> &Facts {
        &self.facts
    }
    /// Every total with the lines and signs that make it up.
    pub fn subtotals(&self) -> impl Iterator<Item = (Line, &'static [(Line, i32)])> {
        self.totals().iter().map(|(t, p, _)| (*t, *p))
    }

    fn is_bank(&self) -> bool {
        self.template == Template::Bank
    }
    fn totals(&self) -> &'static [(Line, &'static [(Line, i32)], Option<Line>)] {
        if self.is_bank() { rules::BANK_SUBTOTALS } else { rules::SUBTOTALS }
    }

    /// Share of assets, liabilities and operating costs that sits in named lines
    /// rather than in computed remainders.
    pub fn mapped(&self, c: Col) -> Option<f64> {
        let v = |l| self.value(l, c);
        let abs = |l| v(l).unwrap_or_default().abs();
        let costs = if self.is_bank() { Decimal::ZERO } else { v(Line::Revenue)? - v(Line::OperatingIncome)? };
        let whole = v(Line::TotalAssets)? + v(Line::TotalLiabilities)? + costs;
        let rest = [
            Line::OtherCurrentAssets,
            Line::OtherAssets,
            Line::OtherCurrentLiabilities,
            Line::OtherLiabilities,
            Line::OtherOperating,
        ]
        .into_iter()
        .map(abs)
        .sum::<Decimal>();
        f64::try_from(Decimal::ONE - rest.checked_div(whole)?).ok()
    }

    /// The most recent count of shares outstanding.
    pub fn shares_outstanding(&self) -> Option<Sourced> {
        let latest = |tag: &str| {
            let f = self.facts.tag(tag).iter().max_by_key(|f| (f.end, f.filed))?;
            let x = Sourced { value: f.val, how: How::Reported, facts: vec![self.facts.reference(tag, f)] };
            Some((f.end, self.on_todays_basis(x, false)))
        };
        let average = self.columns().rev().find_map(|c| self.get(Line::DilutedShares, c).cloned());
        let count = [latest("EntityCommonStockSharesOutstanding"), latest("CommonStockSharesOutstanding")].into_iter().flatten().max_by_key(|x| x.0);
        // A count for one share class, or in the wrong scale, is far from the average.
        let plausible = |best: &Sourced| {
            average.as_ref().is_none_or(|a| best.value > Decimal::ZERO && best.value < a.value * Decimal::TWO && best.value * Decimal::TWO > a.value)
        };
        let newest = self.column(self.latest_balance()).end;
        match count {
            Some((end, best)) if plausible(&best) && (newest - end).num_days() < 200 => Some(best),
            // Companies with several share classes file a count for each, which this data leaves out.
            _ => average.map(|a| Sourced { how: How::Derived("diluted average; no usable count of all shares".into()), ..a }),
        }
    }

    fn find(&self, tag: &str, l: Line, c: Col) -> Option<FactRef> {
        let col = &self.columns[c.0];
        let f: &Fact = if is_instant(l) {
            if col.kind == ColumnKind::PriorYearToDate {
                return None;
            }
            self.facts.instant(tag, col.end)?
        } else {
            self.facts.duration(tag, col.start, col.end)?
        };
        Some(self.facts.reference(tag, f))
    }

    fn first(&self, tags: Any, l: Line, c: Col) -> Option<(usize, FactRef)> {
        tags.iter().enumerate().find_map(|(i, t)| Some((i, self.find(t, l, c)?)))
    }

    fn resolve(&self, l: Line, c: Col) -> Option<Sourced> {
        if l == Line::Trademarks && self.find(rules::ALL_INTANGIBLES, l, c).is_some() {
            return None;
        }
        let rules = if self.is_bank() { rules::bank_rules(l) } else { rules::rules(l) };
        for (r, rule) in rules.iter().enumerate() {
            let mut got = match rule {
                Rule::Tag(tags) => {
                    let Some((i, f)) = self.first(tags, l, c) else { continue };
                    let how = if i == 0 && r == 0 { How::Reported } else { How::Alternate };
                    Sourced { value: f.val, how, facts: vec![f] }
                }
                Rule::Sum(groups) | Rule::All(groups) => {
                    let facts: Vec<_> = groups.iter().filter_map(|g| Some(self.first(g, l, c)?.1)).collect();
                    if facts.is_empty() || matches!(rule, Rule::All(_)) && facts.len() < groups.len() {
                        continue;
                    }
                    let value = facts.iter().map(|f| f.val).sum();
                    let how = if facts.len() == 1 { How::Alternate } else { How::Derived("sum of reported parts".into()) };
                    Sourced { value, how, facts }
                }
            };
            if rules::is_outflow(l) {
                got.value = -got.value;
            }
            return Some(got);
        }
        None
    }

    /// Some filers name what they owe suppliers once a year, and in between only a total with
    /// accrued costs. The two do not compare, so every column has the kind of the last annual report.
    fn one_kind_of_payables(&mut self) {
        let broad = |x: &Sourced| x.facts.iter().any(|f| &*f.tag == rules::BROAD_PAYABLES);
        let Some(wanted) = self.get(Line::Payables, self.last_annual()).map(broad) else { return };
        for c in self.columns() {
            if self.get(Line::Payables, c).is_some_and(|x| broad(x) != wanted) {
                let other = wanted.then(|| self.find(rules::BROAD_PAYABLES, Line::Payables, c)).flatten();
                self.put(Line::Payables, c, other.map(|f| Sourced { value: f.val, how: How::Alternate, facts: vec![f] }));
            }
        }
    }

    fn put(&mut self, l: Line, c: Col, s: Option<Sourced>) {
        self.values.get_mut(&l).unwrap()[c.0] = s;
    }

    /// A figure worked out from others, or the filing's own if one of these tags agrees with it.
    fn agreeing(&self, tags: Any, l: Line, c: Col, terms: &[(Line, i32)], how: &str) -> Option<Sourced> {
        let mut value = Decimal::ZERO;
        let mut facts = vec![];
        for &(t, sign) in terms {
            let x = self.get(t, c)?;
            value += x.value * Decimal::from(sign);
            facts.extend(x.facts.clone());
        }
        if let Some(f) = tags.iter().filter_map(|t| self.find(t, l, c)).find(|f| f.val == value) {
            return Some(Sourced { value, how: How::Reported, facts: vec![f] });
        }
        Some(Sourced { value, how: How::Derived(how.into()), facts })
    }

    /// The parts of a bank's income that filers tag in different ways, worked out from the
    /// totals they all report, so that every statement adds up.
    fn derive_bank(&mut self) {
        use Line::*;
        for c in self.columns() {
            let paid = self.agreeing(rules::BANK_INTEREST_PAID, InterestPaid, c, &[(InterestEarned, 1), (NetInterestIncome, -1)], "interest income less net interest income");
            self.put(InterestPaid, c, paid);
            let fees = self.first(&["NoninterestIncome"], Fees, c).map(|(_, f)| Sourced { value: f.val, how: How::Reported, facts: vec![f] }).or_else(|| {
                let (net, (_, all)) = (self.get(NetInterestIncome, c)?, self.first(rules::BANK_REVENUE, Revenue, c)?);
                let mut facts = vec![all];
                let value = facts[0].val - net.value;
                facts.extend(net.facts.clone());
                Some(Sourced { value, how: How::Derived("reported net revenue less net interest income".into()), facts })
            });
            self.put(Fees, c, fees);
            let revenue = self.agreeing(rules::BANK_REVENUE, Revenue, c, &[(NetInterestIncome, 1), (Fees, 1)], "net interest income plus all other income");
            self.put(Revenue, c, revenue);
            let how = "revenue less operating costs less pre-tax income; the filing tags only part of it";
            let provision = self.agreeing(rules::BANK_PROVISION, Provision, c, &[(Revenue, 1), (BankCosts, -1), (PretaxIncome, -1)], how);
            self.put(Provision, c, provision);
            // Some banks tag preferred stock at its par value, which is nothing.
            if self.value(PreferredEquity, c) == Some(Decimal::ZERO) && self.value(PreferredDividends, c).is_some_and(|x| x > Decimal::ZERO) {
                self.put(PreferredEquity, c, None);
            }
        }
    }

    /// Fills lines that are computed rather than looked up, in dependency order.
    fn derive(&mut self) {
        for c in self.columns() {
            if !self.is_bank() && self.get(Line::OperatingIncome, c).is_none() {
                let d = self.derive_operating_income(c);
                self.put(Line::OperatingIncome, c, d);
            }
            if self.get(Line::NetIncome, c).is_none() && let Some((all, theirs)) = self.get(Line::NetIncomeAll, c).zip(self.get(Line::MinorityIncome, c)) {
                let facts = all.facts.iter().chain(&theirs.facts).cloned().collect();
                let how = How::Derived("net income incl. minorities less the minority share".into());
                let d = Sourced { value: all.value - theirs.value, how, facts };
                self.put(Line::NetIncome, c, Some(d));
            }
            if self.get(Line::NetCashChange, c).is_none() {
                let tag = "CashCashEquivalentsRestrictedCashAndRestrictedCashEquivalentsPeriodIncreaseDecreaseExcludingExchangeRateEffect";
                let d = self.find(tag, Line::NetCashChange, c).map(|f| {
                    let mut facts = vec![f];
                    let mut value = facts[0].val;
                    if let Some(fx) = self.get(Line::CurrencyEffect, c) {
                        value += fx.value;
                        facts.extend(fx.facts.clone());
                    }
                    Sourced { value, how: How::Derived("change before currency effect, plus currency effect".into()), facts }
                });
                self.put(Line::NetCashChange, c, d);
            }
            if self.get(Line::ParentEquity, c).is_none() {
                let all = "StockholdersEquityIncludingPortionAttributableToNoncontrollingInterest";
                let d = self.find(all, Line::ParentEquity, c).map(|f| {
                    let mut facts = vec![f];
                    let mut value = facts[0].val;
                    if let Some(m) = self.get(Line::MinorityEquity, c) {
                        value -= m.value;
                        facts.extend(m.facts.clone());
                    }
                    Sourced { value, how: How::Derived("total equity less minority interests".into()), facts }
                });
                self.put(Line::ParentEquity, c, d);
            }
            if self.get(Line::TotalLiabilities, c).is_none() {
                let v = |l| self.value(l, c);
                let d = v(Line::TotalAssets).zip(v(Line::ParentEquity)).map(|(a, e)| {
                    let rest = [Line::TemporaryEquity, Line::MinorityEquity].into_iter().filter_map(v).sum::<Decimal>();
                    let facts = [Line::TotalAssets, Line::ParentEquity, Line::TemporaryEquity, Line::MinorityEquity]
                        .into_iter()
                        .filter_map(|l| self.get(l, c))
                        .flat_map(|s| s.facts.clone())
                        .collect();
                    let how = How::Derived("total assets less all equity; the filing gives no total".into());
                    Sourced { value: a - e - rest, how, facts }
                });
                self.put(Line::TotalLiabilities, c, d);
            }
            for &(total, parts, rest) in self.totals() {
                let sum = |s: &Statements| -> Decimal {
                    let known = parts.iter().filter(|p| Some(p.0) != rest);
                    known.filter_map(|&(l, sign)| Some(s.value(l, c)? * Decimal::from(sign))).sum()
                };
                match rest {
                    Some(r) if self.get(r, c).is_none() => {
                        // An income remainder without the line it starts from would be meaningless.
                        // On the other statements it is simply large, and is flagged as such.
                        let usable = total.section() != Section::Income || self.get(parts[0].0, c).is_some();
                        let d = self.value(total, c).filter(|_| usable).map(|t| {
                            let sign = parts.iter().find(|p| p.0 == r).unwrap().1;
                            let facts = self.get(total, c).unwrap().facts.clone();
                            Sourced { value: (t - sum(self)) * Decimal::from(sign), how: How::Remainder, facts }
                        });
                        self.put(r, c, d);
                    }
                    Some(_) => {}
                    None if total == Line::TotalLiabilitiesEquity && self.get(parts[0].0, c).is_some() => {
                        let facts = parts.iter().filter_map(|p| self.get(p.0, c)).flat_map(|s| s.facts.clone()).collect();
                        let how = How::Derived("sum of liabilities and every class of equity".into());
                        self.put(total, c, Some(Sourced { value: sum(self), how, facts }));
                    }
                    None => {}
                }
            }
        }
    }

    /// Operating income for filers that do not tag it. Pre-tax income plus interest
    /// is never used alone: it would sweep in investment gains.
    pub fn derive_operating_income(&self, c: Col) -> Option<Sourced> {
        let l = Line::OperatingIncome;
        let revenue = self.get(Line::Revenue, c)?;
        let mut facts = revenue.facts.clone();
        if let Some(costs) = self.find("CostsAndExpenses", l, c) {
            let mut value = revenue.value - costs.val;
            facts.push(costs);
            let mut how = "revenue less total costs and expenses".to_string();
            if let Some(pretax) = self.value(Line::PretaxIncome, c)
                && (value - pretax).abs() * Decimal::from(1000) < pretax.abs()
            {
                // These costs already include interest, so take it back out.
                let i = self.get(Line::InterestExpense, c)?;
                value += i.value;
                facts.extend(i.facts.clone());
                how = format!("revenue less total costs, adding back the interest they include; {WITH_OTHER_INCOME}");
            }
            return Some(Sourced { value, how: How::Derived(how), facts });
        }
        let mut value = revenue.value;
        for need in [Line::CostOfRevenue, Line::Sga] {
            let s = self.get(need, c)?;
            value -= s.value;
            facts.extend(s.facts.clone());
        }
        if let Some(s) = self.get(Line::ResearchDevelopment, c) {
            value -= s.value;
            facts.extend(s.facts.clone());
        }
        // A large unexplained difference from the non-operating line means a cost was missed.
        if let (Some(pretax), Some(other)) =
            (self.get(Line::PretaxIncome, c), self.find("OtherNonoperatingIncomeExpense", l, c))
        {
            let check = pretax.value - other.val;
            if (check - value).abs() * Decimal::TEN > check.abs() {
                let mut facts = pretax.facts.clone();
                facts.push(other);
                let how = "pre-tax income less reported other income and deductions".into();
                return Some(Sourced { value: check, how: How::Derived(how), facts });
            }
        }
        Some(Sourced { value, how: How::Derived("revenue less each reported operating cost; may miss a cost tagged unusually".into()), facts })
    }
}

fn is_instant(l: Line) -> bool {
    matches!(l.section(), Section::Assets | Section::Liabilities)
        || matches!(
            l,
            Line::RetainedEarnings
                | Line::PreferredEquity
                | Line::FinanceLeases
                | Line::RestrictedCashTotal
                | Line::SharesOutstanding
                | Line::OptionsOutstanding
                | Line::OptionsStrike
                | Line::UnvestedShares
        )
}

fn find_columns(facts: &Facts, years: usize) -> Result<Vec<Column>, StatementsError> {
    // Period ends with a full balance sheet, by form.
    let mut fiscal: BTreeMap<NaiveDate, i32> = BTreeMap::new();
    let mut by_filing: HashMap<&str, (NaiveDate, NaiveDate, Option<i32>)> = HashMap::new();
    let mut balances = vec![];
    for f in facts.tag("Assets") {
        balances.push(f.end);
        let e = by_filing.entry(&f.accn).or_insert((f.end, f.filed, f.fy));
        e.0 = e.0.max(f.end);
    }
    let mut annual: BTreeMap<NaiveDate, NaiveDate> = BTreeMap::new();
    for t in ANCHORS {
        for f in facts.tag(t).iter().filter(|f| f.form.starts_with("10-K")) {
            let Some(start) = f.start else { continue };
            if (350..=380).contains(&(f.end - start).num_days()) && balances.contains(&f.end) {
                annual.entry(f.end).or_insert(start);
            }
        }
    }
    let Some((&last_end, &last_start)) = annual.last_key_value() else { return Err(StatementsError::NoAnnualReport) };
    // A filing's own fiscal year belongs to the last period in it.
    for (end, _, fy) in by_filing.values() {
        if let (Some(fy), true) = (fy, annual.contains_key(end)) {
            fiscal.entry(*end).or_insert(*fy);
        }
    }
    let mut columns = vec![];
    let mut next: Option<i32> = None;
    for (&end, &start) in annual.iter().rev().take(years) {
        let fy = match next {
            // Counting back is safer than old filings, which can carry a later year.
            Some(n) => n - 1,
            None => fiscal.get(&end).copied().unwrap_or_else(|| (end - Days::new(45)).format("%Y").to_string().parse().unwrap()),
        };
        next = Some(fy);
        columns.push(Column { label: label(fy), fiscal_year: fy, start, end, kind: ColumnKind::Annual });
    }
    columns.reverse();

    let quarter = facts.tag("Assets").iter().filter(|f| f.form.starts_with("10-Q")).map(|f| f.end).max();
    if let Some(end) = quarter.filter(|e| (*e - last_end).num_days() > 60) {
        let start = last_end + Days::new(1);
        let reported = ANCHORS.iter().any(|t| facts.duration(t, start, end).is_some());
        if reported {
            let fy = columns.last().unwrap().fiscal_year + 1;
            let months = ((end - start).num_days() as f64 / 30.4).round();
            let shift = start - last_start;
            columns.push(Column {
                label: format!("{months}M {}", label(fy)),
                fiscal_year: fy,
                start,
                end,
                kind: ColumnKind::YearToDate,
            });
            columns.push(Column {
                label: format!("{months}M {}", label(fy - 1)),
                fiscal_year: fy - 1,
                start: last_start,
                end: end - shift,
                kind: ColumnKind::PriorYearToDate,
            });
        }
    }
    Ok(columns)
}

fn label(fy: i32) -> String {
    format!("FY{:02}", fy.rem_euclid(100))
}
