use std::collections::HashMap;

use chrono::NaiveDate;
use rust_decimal::prelude::ToPrimitive;
use tieout_data::market::MarketInputs;
use tieout_data::{Col, Company, FactRef, How, Line, Sourced, Statements, Template};
use tieout_engine::{BuildError, Builder, CellId, Expr, Meta, Model, State, Unit};

use crate::layout::{self, Sheet};
use crate::party::Party;

#[derive(Clone, Debug, Default)]
pub struct Options {
    /// Forecast length. By default five years, or ten when growth starts above 10%.
    pub years: Option<usize>,
    /// Companies to compare with.
    pub peers: Vec<Party>,
    /// A company to buy, for the merger model.
    pub target: Option<Party>,
}

#[derive(Debug)]
pub enum ModelError {
    Unsupported(&'static str),
    NoRevenue,
    Build(BuildError),
}
impl std::fmt::Display for ModelError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            ModelError::Unsupported(why) => write!(f, "{why}. Its filed figures are still available"),
            ModelError::NoRevenue => write!(f, "The latest annual report gives no revenue figure, so there is nothing to forecast from"),
            ModelError::Build(e) => write!(f, "The model could not be built: {e}"),
        }
    }
}
impl std::error::Error for ModelError {}

/// Where a filed or observed cell came from.
#[derive(Clone, Debug)]
pub struct Source {
    pub how: String,
    pub facts: Vec<FactRef>,
}

/// Cells the interface and the solvers need by name.
#[derive(Clone, Copy, Debug)]
pub struct Keys {
    pub price: CellId,
    pub value: CellId,
    pub upside: CellId,
    pub wacc: CellId,
    pub wacc_shift: CellId,
    pub terminal_growth: CellId,
    pub ronic: CellId,
    pub growth_shift: CellId,
    pub margin_shift: CellId,
    pub enterprise: CellId,
    pub exit_value: CellId,
    pub exit_multiple: CellId,
}

/// A company's filed figures as a graph that can be shown and traced. Every company
/// has one; those with a valuation have a [`CompanyModel`] around it.
pub struct Book {
    pub model: Model,
    /// Every assumption at its default.
    pub start: State,
    pub name: String,
    pub ticker: String,
    /// Label of the last full year reported, such as `FY25`.
    pub last_actual: String,
    pub sources: HashMap<CellId, Source>,
    pub sheets: Vec<Sheet>,
    /// Things a careful reader should know before trusting the result.
    pub warnings: Vec<String>,
}

impl Book {
    /// The filed figures alone.
    pub fn filings(c: &Company, s: &Statements) -> Result<Book, ModelError> {
        let market = MarketInputs::default();
        let mut w = Work::new(c, s, &market);
        w.warn_about(c);
        w.history();
        Book::finish(w, c, &[], &[], &[], &[], None)
    }

    fn finish(w: Work, c: &Company, forecast: &[String], peers: &[Party], buyout: &[String], merger: &[String], target: Option<&str>) -> Result<Book, ModelError> {
        let s = w.s;
        let model = w.b.build().map_err(ModelError::Build)?;
        let actual: Vec<String> = s.annual().map(|c| s.column(c).label.clone()).collect();
        let interim: Vec<String> =
            [s.year_to_date(), s.prior_year_to_date()].into_iter().flatten().map(|c| s.column(c).label.clone()).collect();
        Ok(Book {
            start: model.state(),
            name: c.name.clone(),
            ticker: w.ticker.clone(),
            last_actual: actual.last().unwrap().clone(),
            sources: w.sources,
            sheets: layout::sheets(&model, &actual, &interim, forecast, &w.ticker, peers, buyout, merger, target),
            warnings: w.warnings,
            model,
        })
    }
}

pub struct CompanyModel {
    pub book: Book,
    pub keys: Keys,
    pub forecast_labels: Vec<String>,
    pub price_date: NaiveDate,
    /// The balance sheet the valuation starts from, and its date.
    pub balance: (String, NaiveDate),
    pub year_end: NaiveDate,
    /// Standard deviation of yearly growth and of operating margin.
    pub(crate) volatility: (f64, f64),
    /// Unvested awards, and options with their average strike, where usable.
    pub(crate) awards: (Option<f64>, Option<(f64, f64)>),
}

impl std::ops::Deref for CompanyModel {
    type Target = Book;
    fn deref(&self) -> &Book {
        &self.book
    }
}

impl CompanyModel {
    pub fn build(c: &Company, s: &Statements, market: &MarketInputs, o: &Options) -> Result<CompanyModel, ModelError> {
        // Prices count today's shares, so the filings must too.
        let s = &s.clone().restated(market.splits.as_ref().map_or(&[], |x| &x.value));
        if let Some(why) = s.template.unsupported() {
            return Err(ModelError::Unsupported(why));
        }
        debug_assert_eq!(s.template, Template::Industrial);
        let last = s.last_annual();
        if s.value(Line::Revenue, last).is_none_or(|v| v <= 0.into()) {
            return Err(ModelError::NoRevenue);
        }
        let mut w = Work::new(c, s, market);
        w.warn_about(c);
        w.history();
        w.carry_forward();
        let capital = w.capital();
        let plan = w.forecast(o, &capital);
        let keys = w.valuation(&capital, &plan);
        w.comparables(&o.peers, &plan);
        if let Some(q) = &market.quote
            && let Some((low, high)) = q.value.range
        {
            for (key, label, x) in [("YearLow", "Lowest close of the past year", low), ("YearHigh", "Highest close of the past year", high)] {
                let c = w.b.filed(Work::meta(key, None, label, Unit::PerShare, &format!("{}; adjusted for splits", dated(&q.source, q.as_of, q.stale))), x);
                w.keep(c);
            }
        }
        let buyout = w.buyout(&capital, &plan);
        let merger = o.target.as_ref().map(|t| w.merger(t, &plan)).unwrap_or_default();
        let volatility = w.volatility();
        let (unvested, options) = w.awards();
        let past = |c: Option<CellId>| Some(c.and_then(|c| w.number(c))?);
        let awards = (past(unvested), options.and_then(|(n, k)| past(Some(n)).zip(past(Some(k)))));
        let balance = (w.label(w.balance), s.column(w.balance).end);
        let price_date = w.price_date;
        Ok(CompanyModel {
            book: Book::finish(w, c, &plan.labels, &o.peers, &buyout, &merger, o.target.as_ref().map(|t| t.ticker.as_str()))?,
            keys,
            forecast_labels: plan.labels,
            price_date,
            balance,
            year_end: s.column(last).end,
            volatility,
            awards,
        })
    }

    /// Inputs still without a value that the valuation needs: figures no source gave.
    pub fn missing(&self, s: &State) -> Vec<CellId> {
        self.missing_for(s, self.keys.value)
    }

    /// Inputs without a value that a figure depends on, however indirectly.
    pub fn missing_for(&self, s: &State, of: CellId) -> Vec<CellId> {
        use tieout_engine::Kind;
        let (mut seen, mut next) = (std::collections::BTreeSet::from([of]), vec![of]);
        while let Some(c) = next.pop() {
            next.extend(self.model.precedents(c).into_iter().filter(|&p| seen.insert(p)));
        }
        seen.into_iter().filter(|&c| self.model.cell(c).kind == Kind::Input && self.model.get(s, c).is_nan()).collect()
    }
}

/// A source with its date, for a note.
pub(crate) fn dated(source: &str, d: Option<NaiveDate>, stale: bool) -> String {
    let when = d.map(|d| format!(", {}", d.format("%-d %b %Y"))).unwrap_or_default();
    format!("{source}{when}{}", if stale { " (old copy; the source could not be reached)" } else { "" })
}

/// The model under construction.
pub(crate) struct Work<'a> {
    pub b: Builder,
    pub s: &'a Statements,
    pub market: &'a MarketInputs,
    pub cells: HashMap<String, CellId>,
    pub sources: HashMap<CellId, Source>,
    pub warnings: Vec<String>,
    pub price_date: NaiveDate,
    pub ticker: String,
    /// The balance sheet the valuation starts from.
    pub balance: Col,
}

impl<'a> Work<'a> {
    fn new(c: &Company, s: &'a Statements, market: &'a MarketInputs) -> Self {
        let price_date =
            market.quote.as_ref().map_or_else(|| chrono::Local::now().date_naive(), |q| q.value.date);
        let mut warnings = vec![];
        let balance = starting_balance(s, &mut warnings);
        Work {
            b: Builder::new(),
            s,
            market,
            cells: HashMap::new(),
            sources: HashMap::new(),
            warnings,
            price_date,
            ticker: c.tickers.first().cloned().unwrap_or_else(|| format!("CIK {}", c.cik)),
            balance,
        }
    }

    fn warn_about(&mut self, c: &Company) {
        let latest = self.s.column(self.s.latest_balance()).end;
        let age = (self.price_date - latest).num_days();
        if age > 200 {
            self.warnings.push(format!(
                "The latest figures are {age} days old ({latest}). The company may now report under another SEC number."
            ));
        }
        if c.facts.tag("ProceedsFromCollectionOfFinanceReceivables").iter().any(|f| (latest - f.end).num_days() < 800) {
            self.warnings.push(
                "It has a finance arm whose loans and debt are mixed with the industrial business. Treat its debt, coverage and equity value with care.".into(),
            );
        }
        if self.s.operating_income_has_affiliates() {
            self.warnings.push("Its operating income can only be read together with the profit of affiliates and other income. Its stakes in affiliates are therefore not added again.".into());
        }
        let pension = ["PensionAndOtherPostretirementDefinedBenefitPlansLiabilitiesNoncurrent", "DefinedBenefitPensionPlanLiabilitiesNoncurrent"]
            .iter()
            .find_map(|t| [self.balance, self.s.last_annual()].into_iter().find_map(|c| self.s.facts().instant(t, self.s.column(c).end)))
            .and_then(|f| f.val.to_f64());
        if let Some(p) = pension.filter(|p| *p > 0.01 * self.past(Line::TotalAssets, self.s.last_annual()).unwrap_or(f64::INFINITY)) {
            self.warnings.push(format!("It owes ${:.1}bn on pension and retiree health plans, which the value per share does not deduct.", p / 1e9));
        }
        if !self.s.is_tied(self.s.last_annual()) {
            self.warnings.push("The latest annual statements do not fully tie. See the Filings screen.".into());
        }
        self.warnings.extend(self.market.problems.iter().cloned());
    }

    /// Quarterly reports leave out lines that the annual report gives. Left out is not zero,
    /// so the valuation takes the annual figure for those, and says so.
    fn carry_forward(&mut self) {
        use Line::*;
        let annual = self.s.last_annual();
        if self.balance == annual {
            return;
        }
        let (bs, year) = (self.label(self.balance), self.label(annual));
        let assets = self.past(TotalAssets, annual).unwrap_or(f64::INFINITY);
        let mut names = vec![];
        for l in [Cash, ShortInvestments, LongInvestments, ShortDebt, LongDebt, FinanceLeases, TemporaryEquity, MinorityEquity] {
            let Some(old) = self.line(l, &year).filter(|_| self.line(l, &bs).is_none()) else { continue };
            let v = self.past(l, annual).unwrap_or(0.0);
            if v == 0.0 {
                continue;
            }
            self.formula(&format!("Carried{}", l.key()), None, l.label(), Unit::Money, &format!("carried from {year}; the latest quarterly report does not give it"), old);
            if v.abs() > 0.001 * assets {
                names.push(format!("{} (${:.1}bn)", l.label().to_lowercase(), v / 1e9));
            }
        }
        if !names.is_empty() {
            self.warnings.push(format!("The latest quarterly report leaves out {}. The {year} figure is used instead.", names.join(", ")));
        }
    }

    /// A line of the starting balance sheet, or the annual figure carried forward.
    pub fn opening(&self, l: Line, bs: &str) -> Option<CellId> {
        self.line(l, bs).or_else(|| self.cells.get(&format!("Carried{}", l.key())).copied())
    }
    pub fn opening_debt(&self, bs: &str) -> Option<Expr> {
        let v: Vec<Expr> = [Line::ShortDebt, Line::LongDebt].iter().filter_map(|&l| self.opening(l, bs).map(Expr::from)).collect();
        (!v.is_empty()).then(|| tieout_engine::sum(v))
    }

    pub fn label(&self, c: Col) -> String {
        self.s.column(c).label.clone()
    }

    /// Historical value as a plain number.
    pub fn past(&self, l: Line, c: Col) -> Option<f64> {
        self.s.value(l, c)?.to_f64()
    }

    pub fn find(&self, key: &str, period: &str) -> Option<CellId> {
        self.cells.get(&format!("{key}.{period}")).copied()
    }
    /// The value of a cell that holds a plain number.
    pub fn number(&self, c: CellId) -> Option<f64> {
        match self.b.cell(c).expr {
            Expr::Num(x) if x.is_finite() => Some(x),
            _ => None,
        }
    }
    /// Unvested awards, and options with their average strike, from the last annual report.
    /// Counts beyond a tenth of the shares are taken to be misread and left out.
    pub fn awards(&self) -> (Option<CellId>, Option<(CellId, CellId)>) {
        let year = self.s.last_annual();
        let last = self.label(year);
        let shares = self.past(Line::DilutedShares, year).unwrap_or(f64::INFINITY);
        let usable = |l: Line| self.past(l, year).filter(|x| *x > 0.0 && *x < 0.1 * shares).and_then(|_| self.line(l, &last));
        (usable(Line::UnvestedShares), usable(Line::OptionsOutstanding).zip(self.line(Line::OptionsStrike, &last)))
    }
    /// The cell for a line in a period, if the company has that line.
    pub fn line(&self, l: Line, period: &str) -> Option<CellId> {
        self.find(l.key(), period)
    }
    /// Like `line`, but a missing line counts as nothing in a sum.
    pub fn or_zero(&self, l: Line, period: &str) -> Expr {
        self.line(l, period).map_or(Expr::Num(0.0), Expr::from)
    }

    fn meta(key: &str, period: Option<&str>, label: &str, unit: Unit, note: &str) -> Meta {
        let full = period.map_or(key.to_string(), |p| format!("{key}.{p}"));
        let m = Meta::new(full, label, unit).note(note);
        match period {
            Some(p) => m.period(p),
            None => m,
        }
    }
    fn keep(&mut self, c: CellId) -> CellId {
        self.cells.insert(self.b.cell(c).key.clone(), c);
        c
    }

    pub fn formula(&mut self, key: &str, period: Option<&str>, label: &str, unit: Unit, note: &str, e: impl Into<Expr>) -> CellId {
        let c = self.b.formula(Self::meta(key, period, label, unit, note), e);
        self.keep(c)
    }
    pub fn input(&mut self, key: &str, period: Option<&str>, label: &str, unit: Unit, note: &str, v: f64) -> CellId {
        let c = self.b.input(Self::meta(key, period, label, unit, note), v);
        self.keep(c)
    }
    pub fn tear(&mut self, key: &str, period: Option<&str>, label: &str, unit: Unit, note: &str) -> CellId {
        let c = self.b.tear(Self::meta(key, period, label, unit, note), 0.0);
        self.keep(c)
    }
    pub fn filed(&mut self, key: &str, period: Option<&str>, label: &str, unit: Unit, x: &Sourced) -> CellId {
        let how = match &x.how {
            How::Reported => "as reported".to_string(),
            How::Alternate => "as reported, under this filer's own choice of tag".into(),
            How::Derived(d) => format!("derived: {d}"),
            How::Remainder => "remainder".into(),
        };
        let c = self.b.filed(Self::meta(key, period, label, unit, &how), x.value.to_f64().unwrap_or(f64::NAN));
        self.sources.insert(c, Source { how, facts: x.facts.clone() });
        self.keep(c)
    }
    /// A figure taken as given from outside this company's own filings.
    pub fn known(&mut self, key: &str, period: &str, label: &str, unit: Unit, note: &str, v: f64) -> CellId {
        let c = self.b.filed(Self::meta(key, Some(period), label, unit, note), v);
        self.keep(c)
    }
    /// An assumption taken from a dated outside source.
    pub fn observed(&mut self, key: &str, label: &str, unit: Unit, v: Option<f64>, note: String) -> CellId {
        self.input(key, None, label, unit, &note, v.unwrap_or(f64::NAN))
    }
}

/// The latest balance sheet, unless a quarterly one leaves out cash, debt or investments
/// that the annual report gives. A figure left out is not a figure of zero.
fn starting_balance(s: &Statements, warnings: &mut Vec<String>) -> Col {
    let (latest, annual) = (s.latest_balance(), s.last_annual());
    let total = |lines: &[Line], c: Col| -> Option<f64> {
        let v: Vec<f64> = lines.iter().filter_map(|&l| s.value(l, c)?.to_f64()).collect();
        (!v.is_empty()).then(|| v.iter().sum())
    };
    let assets = total(&[Line::TotalAssets], annual).unwrap_or(f64::INFINITY);
    for (lines, name) in [
        (&[Line::Cash][..], "cash"),
        (&[Line::ShortDebt, Line::LongDebt], "debt"),
        (&[Line::ShortInvestments, Line::LongInvestments], "investments"),
    ] {
        if latest != annual && total(lines, latest).is_none() && total(lines, annual).is_some_and(|v| v > 0.01 * assets) {
            warnings.push(format!(
                "The latest quarterly report does not give total {name}, so the valuation starts from the {} annual balance sheet.",
                s.column(annual).label
            ));
            return annual;
        }
    }
    latest
}
