//! Which cells appear on which screen, in what order. No drawing.

use tieout_data::{Line, Section};
use tieout_engine::{CellId, Kind, Model};

use crate::comps::{METRICS, STATISTICS, STATS};
use crate::range::METHODS;
use crate::party::Party;
use crate::rest::Rest;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SheetId {
    Filings,
    Forecast,
    /// The first forecast year: what is reported, and what is left of it.
    Stub,
    Capital,
    Value,
    Peers,
    Buyout,
    Merger,
    Range,
    Credit,
    Risk,
    Options,
    /// Has no rows: it compares models of the past, which are not part of this one.
    Hindcast,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Style {
    Heading,
    Line,
    Total,
    /// A ratio or measure derived from the lines around it.
    Ratio,
}

#[derive(Clone, Debug)]
pub struct Row {
    pub label: String,
    pub style: Style,
    pub cells: Vec<Option<CellId>>,
    /// On a heading, what its columns hold where that is not what the screen's columns say: in short, and in full.
    pub names: Vec<(String, String)>,
}

#[derive(Clone, Debug)]
pub struct Sheet {
    pub id: SheetId,
    pub title: &'static str,
    /// Column headings; empty for sheets that are a list of single figures.
    pub columns: Vec<String>,
    /// How many of the columns are actual results.
    pub actual: usize,
    pub rows: Vec<Row>,
    /// Rows before this hold a single figure; from here on there is one for each column.
    pub terms: usize,
}

use Style::{Heading, Line as Plain, Ratio, Total};

fn table(m: &Model, columns: &[String], spec: &[(&str, Style)]) -> Vec<Row> {
    let mut rows: Vec<Row> = vec![];
    for &(key, style) in spec {
        if style == Heading {
            rows.push(Row { label: key.into(), style, cells: vec![], names: vec![] });
            continue;
        }
        let cells: Vec<_> = columns.iter().map(|p| m.find(&format!("{key}.{p}"))).collect();
        // Prefer the forecast's wording, which is the more specific of the two.
        let Some(&c) = cells.iter().rev().flatten().next() else { continue };
        rows.push(Row { label: m.cell(c).label.clone(), style, cells, names: vec![] });
    }
    said(rows)
}

/// A heading with nothing under it says nothing.
fn said(mut rows: Vec<Row>) -> Vec<Row> {
    let keep: Vec<bool> = (0..rows.len()).map(|i| rows[i].style != Heading || rows.get(i + 1).is_some_and(|r| r.style != Heading)).collect();
    let mut k = keep.into_iter();
    rows.retain(|_| k.next().unwrap());
    rows
}

fn list(m: &Model, spec: &[(&str, Style)]) -> Vec<Row> {
    let rows = spec
        .iter()
        .filter_map(|&(key, style)| {
            if style == Heading {
                return Some(Row { label: key.into(), style, cells: vec![], names: vec![] });
            }
            let c = m.find(key)?;
            Some(Row { label: m.cell(c).label.clone(), style, cells: vec![Some(c)], names: vec![] })
        })
        .collect::<Vec<_>>();
    said(rows)
}

pub(crate) fn sheets(m: &Model, actual: &[String], interim: &[String], forecast: &[String], ticker: &str, others: &[Party], buyout: &[String], merger: &[String], credit: Option<&[String]>, target: Option<&str>, rest: Option<&Rest>) -> Vec<Sheet> {
    let mut filed: Vec<(&str, Style)> = vec![];
    for (section, name) in [
        (Section::Income, "Income statement"),
        (Section::Assets, "Assets"),
        (Section::Liabilities, "Liabilities & equity"),
        (Section::CashFlow, "Cash flow"),
        (Section::Memo, "Also reported"),
    ] {
        filed.push((name, Heading));
        for l in Line::ALL.iter().filter(|l| l.section() == section) {
            filed.push((l.key(), if l.is_total() { Total } else { Plain }));
        }
    }
    filed.push(("Analysis", Heading));
    for k in RATIOS {
        filed.push((k, Ratio));
    }
    let mut columns = actual.to_vec();
    columns.extend_from_slice(interim);
    let filings = Sheet { id: SheetId::Filings, title: "Filings", rows: table(m, &columns, &filed), actual: columns.len(), columns, terms: 0 };
    if forecast.is_empty() {
        return vec![filings];
    }

    let shown = &actual[actual.len().saturating_sub(3)..];
    let mut columns = shown.to_vec();
    columns.extend_from_slice(forecast);
    let bank = m.find("OpeningCommon").is_some();
    let (yearly, rates, worth) = if bank { (BANK_FORECAST, BANK_CAPITAL, BANK_VALUE) } else { (FORECAST, CAPITAL, VALUE) };
    let plan = Sheet { id: SheetId::Forecast, title: "Forecast", rows: table(m, &columns, yearly), actual: shown.len(), columns, terms: 0 };
    let this = rest.map(|r| stub(m, r, if bank { BANK_STUB } else { STUB }));
    let capital = Sheet { id: SheetId::Capital, title: "Capital", columns: vec![], actual: 0, rows: list(m, rates), terms: usize::MAX };
    let value = Sheet { id: SheetId::Value, title: "Value", columns: vec![], actual: 0, rows: list(m, worth), terms: usize::MAX };
    let risk = deal(m, SheetId::Risk, "Risk", 0, forecast, RISK, LUCK, None);
    let hindcast = Sheet { id: SheetId::Hindcast, title: "Hindcast", columns: vec![], actual: 0, rows: vec![], terms: 0 };
    if bank {
        return [Some(filings), Some(plan), this, Some(capital), Some(value), Some(risk), Some(hindcast)].into_iter().flatten().collect();
    }
    let options = Sheet { id: SheetId::Options, title: "Options", columns: vec![], actual: 0, rows: list(m, OPTIONS), terms: usize::MAX };
    let years = credit.map_or(vec![], |past| past.iter().chain(forecast).cloned().collect::<Vec<_>>());
    let lending = deal(m, SheetId::Credit, "Credit", credit.map_or(0, |past| past.len()), &years, CREDIT, LENDING, None);
    let mut all = vec![filings, plan];
    all.extend(this);
    all.extend([capital, value, peers(m, ticker, others, buyout.get(1).map_or("", |s| s), actual.last().map_or("", |s| s), interim), deal(m, SheetId::Buyout, "LBO", 1, buyout, BUYOUT, SCHEDULE, None), deal(m, SheetId::Merger, "Merger", 0, merger, MERGER, COMBINED, target), range(m), lending, risk, options, hindcast]);
    all
}

/// Whether the screen for the partly reported year has a row for this figure.
pub(crate) fn in_stub(key: &str, bank: bool) -> bool {
    if bank { BANK_STUB } else { STUB }.iter().any(|r| r.0 == key)
}

/// Last year and this one, each in the months reported by now and the months after them.
fn stub(m: &Model, r: &Rest, spec: &[(&str, Style)]) -> Sheet {
    let columns = [&r.before, &r.then, &r.last, &r.filed, &r.left, &r.year].map(String::clone).to_vec();
    let mut rows = table(m, &columns, spec);
    for row in rows.iter_mut().filter(|row| row.cells[..].len() == 6 && row.cells[3].is_none()) {
        // A line that the quarterly report leaves out is estimated.
        let key = row.cells[5].map(|c| m.cell(c).key.split('.').next().unwrap_or_default().to_string());
        row.cells[3] = key.and_then(|k| m.find(&format!("Estimated{k}.{}", r.filed)));
    }
    Sheet { id: SheetId::Stub, title: "Stub", actual: 4, columns, rows, terms: 0 }
}

/// One row per method of valuing the shares, in the order they are drawn.
fn range(m: &Model) -> Sheet {
    let rows = METHODS
        .iter()
        .map(|(label, keys, _)| Row { label: label.to_string(), style: Plain, cells: keys.iter().map(|k| m.find(k)).collect(), names: vec![] })
        .filter(|r| r.cells.iter().any(|c| c.is_some()))
        .collect();
    Sheet { id: SheetId::Range, title: "Range", actual: 3, columns: ["Low", "Middle", "High"].map(String::from).to_vec(), rows, terms: 0 }
}

/// Figures about other companies that no filing gives, to be typed in.
fn unfiled(m: &Model, tickers: &[&str]) -> Vec<Row> {
    let mut rows = vec![];
    for id in m.ids() {
        let c = m.cell(id);
        let whose = c.period.as_deref().unwrap_or_default();
        if c.kind == Kind::Input && c.key.starts_with("Other") && tickers.iter().any(|t| whose.strip_prefix(t).is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))) {
            rows.push(Row { label: format!("{} {whose}", c.label), style: Plain, cells: vec![Some(id)], names: vec![] });
        }
    }
    if !rows.is_empty() {
        rows.insert(0, Row { label: "Not filed: type these".into(), style: Heading, cells: vec![], names: vec![] });
    }
    rows
}

/// A list of terms and results, then a table by year.
fn deal(m: &Model, id: SheetId, title: &'static str, actual: usize, columns: &[String], terms: &[(&str, Style)], years: &[(&str, Style)], about: Option<&str>) -> Sheet {
    let mut rows = if columns.is_empty() { vec![] } else { list(m, terms) };
    if let Some(t) = about {
        // First, because nothing else can be calculated without them.
        rows.splice(0..0, unfiled(m, &[t]));
    }
    let terms = rows.len();
    rows.extend(table(m, columns, years));
    Sheet { id, title, actual, columns: columns.to_vec(), rows, terms }
}

const CREDIT: &[(&str, Style)] = &[
    ("Where it stands", Heading),
    ("Debt", Plain),
    ("InterestCoverage", Plain),
    ("DebtSpread", Plain),
    ("DefaultRate", Ratio),
    ("AltmanWorking", Ratio),
    ("AltmanRetained", Ratio),
    ("AltmanProfit", Ratio),
    ("AltmanMarket", Ratio),
    ("AltmanSales", Ratio),
    ("AltmanBook", Ratio),
    ("AltmanZ", Total),
    ("AltmanZ2", Total),
    ("What it could borrow", Heading),
    ("TargetLeverage", Plain),
    ("TargetCoverage", Plain),
    ("CapacitySpread", Plain),
    ("CapacityRate", Ratio),
    ("CapacityByLeverage", Plain),
    ("CapacityByCoverage", Plain),
    ("DebtCapacity", Total),
    ("DebtRoom", Ratio),
    ("In a downturn", Heading),
    ("DownsideRevenue", Plain),
    ("DownsideMargin", Plain),
    ("DownsideCapex", Plain),
    ("DownsideYears", Plain),
    ("StressOpeningCash", Plain),
    ("StressOpeningDebt", Plain),
    ("CashNeed", Total),
    ("PeakLeverage", Ratio),
    ("WorstCoverage", Ratio),
    ("WorstSpread", Ratio),
    ("If it failed", Heading),
    ("DistressCapex", Plain),
    ("DistressEbitda", Plain),
    ("DistressMultiple", Plain),
    ("DistressValue", Total),
    ("AdminShare", Plain),
    ("AdminCosts", Plain),
    ("SecuredDebt", Plain),
    ("SecuredClaim", Ratio),
    ("PaidSecured", Plain),
    ("TradeClaims", Plain),
    ("UnsecuredClaims", Ratio),
    ("PaidUnsecured", Plain),
    ("LeftForOwners", Plain),
    ("SecuredRecovery", Ratio),
    ("UnsecuredRecovery", Total),
    ("UsualRecovery", Plain),
];
const LENDING: &[(&str, Style)] = &[
    ("Ratios", Heading),
    ("Borrowings", Plain),
    ("DebtToEbitda", Total),
    ("Leverage", Plain),
    ("EbitdaCoverage", Plain),
    ("Coverage", Plain),
    ("ImpliedSpread", Ratio),
    ("FundsToDebt", Plain),
    ("FlowToDebt", Plain),
    ("DebtToCapital", Plain),
    ("The downturn", Heading),
    ("StressLeft", Ratio),
    ("StressRevenue", Plain),
    ("StressEbitda", Total),
    ("StressInterest", Plain),
    ("StressTax", Plain),
    ("StressWorking", Plain),
    ("StressCapex", Plain),
    ("StressDividends", Plain),
    ("StressFiled", Plain),
    ("StressFlow", Total),
    ("StressCash", Plain),
    ("StressBorrowing", Plain),
    ("StressLeverage", Ratio),
    ("StressCoverage", Ratio),
    ("StressSpread", Ratio),
];

const BUYOUT: &[(&str, Style)] = &[
    ("Price", Heading),
    ("OfferPremium", Plain),
    ("OfferPrice", Plain),
    ("EntryMultiple", Ratio),
    ("ExitShift", Plain),
    ("ExitMultiple", Ratio),
    ("Financing", Heading),
    ("TermTurns", Plain),
    ("NoteTurns", Plain),
    ("PikTurns", Plain),
    ("TermSpread", Plain),
    ("NoteSpread", Plain),
    ("PikSpread", Plain),
    ("RateFloor", Plain),
    ("TermDiscount", Plain),
    ("NoteDiscount", Plain),
    ("PikDiscount", Plain),
    ("TermInKind", Plain),
    ("NoteInKind", Plain),
    ("PikInKind", Plain),
    ("Amortize", Plain),
    ("Sweep", Plain),
    ("RevolverTurns", Plain),
    ("RevolverFee", Plain),
    ("DebtFee", Plain),
    ("FeeYears", Plain),
    ("InterestLimit", Plain),
    ("AdviceFee", Plain),
    ("CovenantCushion", Plain),
    ("CoverageCovenant", Plain),
    ("Managers", Heading),
    ("RolloverShare", Plain),
    ("OptionPool", Plain),
    ("Uses", Heading),
    ("OfferEquity", Plain),
    ("Refinanced", Plain),
    ("FinancingFees", Plain),
    ("IssueDiscount", Plain),
    ("AdvicePaid", Plain),
    ("UsesTotal", Total),
    ("Sources", Heading),
    ("NewDebt", Plain),
    ("CashFromBalance", Plain),
    ("RolledEquity", Plain),
    ("SponsorEquity", Plain),
    ("SourcesTotal", Total),
    ("Return", Heading),
    ("SponsorIrr", Total),
    ("SponsorMultiple", Plain),
    ("MoneyShort", Ratio),
    ("LeverageWorst", Ratio),
    ("CoverageWorst", Ratio),
    ("BuyoutGain", Plain),
    ("FromGrowth", Ratio),
    ("FromMultiple", Ratio),
    ("FromDebt", Ratio),
    ("FromFees", Ratio),
    ("FromOutside", Ratio),
    ("GainToManagers", Ratio),
    ("SponsorGain", Plain),
    ("Highest price", Heading),
    ("TargetIrr", Plain),
    ("MaxPrice", Total),
];
const MERGER: &[(&str, Style)] = &[
    ("Price", Heading),
    ("DealPremium", Plain),
    ("DealPrice", Plain),
    ("DealEquity", Total),
    ("DealEnterprise", Ratio),
    ("DealMultiple", Ratio),
    ("DealPe", Ratio),
    ("Paid with", Heading),
    ("StockShare", Plain),
    ("CashUsed", Plain),
    ("CashReady", Ratio),
    ("DealFee", Plain),
    ("BorrowSpread", Plain),
    ("NewShares", Plain),
    ("ExchangeRatio", Ratio),
    ("HoldersShare", Ratio),
    ("TargetHolders", Ratio),
    ("Sources", Heading),
    ("StockPaid", Plain),
    ("CashPaid", Plain),
    ("MergerDebt", Plain),
    ("DebtTaken", Plain),
    ("DealSources", Total),
    ("Uses", Heading),
    ("DealEquity", Plain),
    ("DealFees", Plain),
    ("DebtTaken", Plain),
    ("DealUses", Total),
    ("Allocation", Heading),
    ("WriteUp", Plain),
    ("WriteUpLife", Plain),
    ("WriteUpAmount", Plain),
    ("MergerDeferredTax", Plain),
    ("MergerGoodwill", Plain),
    ("Savings", Heading),
    ("Synergies", Plain),
    ("IntegrationCost", Plain),
    ("IntegrationTotal", Ratio),
    ("TargetShift", Plain),
    ("Who brings what", Heading),
    ("ContributionRevenue", Plain),
    ("HeldRevenue", Ratio),
    ("ContributionEbitda", Plain),
    ("HeldEbitda", Ratio),
    ("ContributionNetIncome", Plain),
    ("ContributionCap", Plain),
    ("HoldersInStock", Total),
    ("Exchange ratio each part gives", Heading),
    ("RatioRevenue", Plain),
    ("RatioEbitda", Plain),
    ("RatioNetIncome", Plain),
    ("RatioCap", Plain),
    ("RatioOffered", Total),
    ("Combined balance sheet", Heading),
    ("PfCash", Plain),
    ("PfOther", Plain),
    ("PfWriteUps", Plain),
    ("PfGoodwill", Plain),
    ("PfAssets", Total),
    ("PfDebt", Plain),
    ("PfDeferredTax", Plain),
    ("PfLiabilities", Plain),
    ("PfEquity", Plain),
    ("DealLeverage", Ratio),
    ("PfCheck", Ratio),
];
const COMBINED: &[(&str, Style)] = &[
    ("Earnings", Heading),
    ("NetIncome", Plain),
    ("TargetNet", Plain),
    ("Phase", Plain),
    ("IntegrationTiming", Plain),
    ("Savings", Plain),
    ("MergerInterest", Plain),
    ("ForgoneInterest", Plain),
    ("MergerWear", Plain),
    ("PfNetIncome", Total),
    ("Per share", Heading),
    ("OwnEps", Plain),
    ("PfEps", Plain),
    ("Accretion", Total),
    ("CashAccretion", Ratio),
    ("BreakEven", Plain),
    ("Is it worth it", Heading),
    ("DealReturn", Plain),
];
const SCHEDULE: &[(&str, Style)] = &[
    ("Cash for debt", Heading),
    ("BuyoutRevenue", Plain),
    ("BuyoutEbitda", Total),
    ("BuyoutInterest", Plain),
    ("BuyoutTax", Plain),
    ("BuyoutCapex", Plain),
    ("BuyoutWorking", Plain),
    ("BuyoutFlow", Total),
    ("Sofr", Plain),
    ("Revolver", Heading),
    ("LineOpening", Plain),
    ("LineDrawn", Plain),
    ("BuyoutRevolver", Total),
    ("Term loan", Heading),
    ("LoanOpening", Plain),
    ("LoanInKind", Plain),
    ("LoanDue", Plain),
    ("LoanSwept", Plain),
    ("RecapLoan", Plain),
    ("TermLoan", Total),
    ("Senior notes", Heading),
    ("NotesOpening", Plain),
    ("NotesInKind", Plain),
    ("SeniorNotes", Total),
    ("Pay-in-kind notes", Heading),
    ("PikOpening", Plain),
    ("PikInterest", Plain),
    ("PikNotes", Total),
    ("Dividend paid with new debt", Heading),
    ("RecapTurns", Plain),
    ("RecapFees", Plain),
    ("RecapDiscount", Plain),
    ("RecapDividend", Total),
    ("Debt", Heading),
    ("BuyoutDebt", Total),
    ("BuyoutCash", Plain),
    ("DebtLeverage", Ratio),
    ("BuyoutCoverage", Ratio),
    ("LeverageRoom", Ratio),
    ("CoverageRoom", Ratio),
    ("FundingGap", Ratio),
    ("BuyoutCheck", Ratio),
    ("If sold that year", Heading),
    ("ExitEquity", Plain),
    ("PoolPaid", Plain),
    ("SponsorProceeds", Plain),
    ("Moic", Plain),
    ("Irr", Total),
    ("Sponsor's cash, by year of sale", Heading),
    ("SaleFlow0", Plain),
    ("SaleFlow1", Plain),
    ("SaleFlow2", Plain),
    ("SaleFlow3", Plain),
    ("SaleFlow4", Plain),
    ("SaleFlow5", Plain),
];

/// One column per measure; one row per company, statistic or implied value.
/// What a block of the peers screen shows in each of its columns: a short name, a longer one, the
/// line of a peer and that of this company.
type Measure = (String, String, String, String);

fn peers(m: &Model, ticker: &str, others: &[Party], ahead: &str, last: &str, interim: &[String]) -> Sheet {
    let own = |k: &str| match k {
        "Cap" => "MarketCap".to_string(),
        "Ev" => "MarketEnterprise".into(),
        _ => format!("Own{k}"),
    };
    let first: Vec<Measure> = ["Cap", "Ev", "Growth", "Margin"]
        .iter()
        .map(|s| s.to_string())
        .chain(["", "Ahead"].iter().flat_map(|a| METRICS.iter().map(move |x| format!("{}{a}", x.key))))
        .map(|k| (String::new(), String::new(), format!("Peer{k}.TICKER"), own(&k)))
        .collect();
    let heading = |s: &str, of: &[Measure]| Row { label: s.into(), style: Heading, cells: vec![], names: of.iter().map(|x| (x.0.clone(), x.1.clone())).filter(|x| !x.0.is_empty()).collect() };
    let across = |label: String, style, of: &[Measure], key: &dyn Fn(&Measure) -> String| Row { label, style, cells: of.iter().map(|x| m.find(&key(x))).collect(), names: vec![] };
    let ours = |of: &[Measure]| across(ticker.into(), Total, of, &|x| x.3.clone());
    let theirs = |of: &[Measure]| -> Vec<Row> {
        others.iter().map(|p| across(format!("{} {}", p.ticker, p.name), Plain, of, &|x| {
            let (now, then) = p.so_far.as_ref().map_or(("", ""), |s| (&s.label, &s.before));
            let year = p.years.iter().rfind(|y| y.actual).map_or("", |y| &y.label);
            x.2.replace("TICKER", &p.ticker).replace("YEAR", year).replace("NOW", now).replace("THEN", then)
        })).collect()
    };
    // The statistics of a line of the peers go by the name of that line.
    let statistics = |of: &[Measure]| -> Vec<Row> {
        STATISTICS.iter().map(|(s, name)| across(name.to_string(), if *s == "Median" { Total } else { Ratio }, of, &|x| x.2.replace("Peer", &format!("Stat{s}.")).replace(".TICKER", ""))).collect()
    };
    let mut rows = vec![heading("This company", &first), ours(&first)];
    if !others.is_empty() {
        rows.push(heading("Peers", &[]));
        rows.extend(theirs(&first));
        rows.push(heading("Of the peers", &[]));
        rows.extend(statistics(&first));
        rows.push(heading("Value per share at", &[]));
        rows.extend([("High", "75th percentile", Plain), ("Mid", "Median", Total), ("Low", "25th percentile", Plain)].map(|(s, name, style)| across(name.into(), style, &first, &|x| x.2.replace("Peer", &format!("Comps{s}.")).replace(".TICKER", ""))));
        rows.extend(list(m, FIT));
    }

    let all = |v: &[(&str, &str, &str, &str)]| -> Vec<Measure> { v.iter().map(|x| (x.0.into(), x.1.into(), x.2.into(), x.3.into())).collect() };
    let running: Vec<Measure> = all(&[("Growth", "Revenue growth, last full year", "PeerGrowthPast.TICKER", "OwnGrowthPast"), ("next", "Revenue growth, year ahead", "PeerGrowth.TICKER", "OwnGrowth"), ("EBITDA", "EBITDA margin, LTM", "PeerMargin.TICKER", "OwnMargin")])
        .into_iter()
        .chain(STATS.iter().skip(1).zip(["next", "EBIT", "Net", "Equity", "Debt", "Net debt"]).map(|(s, short)| (short.into(), s.1.into(), format!("Peer{}.TICKER", s.0), format!("Own{}", s.0))))
        .collect();
    rows.push(heading("How they run", &running));
    rows.push(ours(&running));
    if !others.is_empty() {
        rows.extend(theirs(&running));
        rows.extend(statistics(&running));
    }

    // Only the awards and options that the count of shares takes in.
    let mut counted = vec![];
    if let Some(c) = m.find("SharesNow") {
        m.cell(c).expr.for_each_cell(&mut |c| counted.push(m.cell(c).key.clone()));
    }
    let of = |k: &str| counted.iter().find(|c| c.starts_with(k)).cloned().unwrap_or_default();
    let mut steps = all(&[
        ("Price", "Share price", "OtherPrice.TICKER", "Price"),
        ("Shares", "Shares outstanding", "OtherShares.TICKER", "BasicShares"),
        ("Awards", "Unvested awards", "OtherUnvested.TICKER", ""),
        ("Options", "Options", "OtherOptions.TICKER", ""),
        ("Strike", "Average strike", "OtherStrike.TICKER", ""),
        ("Diluted", "Diluted shares, treasury stock method", "PeerDiluted.TICKER", "SharesNow"),
        ("Market", "Market value", "PeerCap.TICKER", "MarketCap"),
        ("+ Debt", "+ Debt", "OtherDebt.TICKER", "Debt"),
        ("+ Pref.", "+ Preferred stock", "OtherPreferred.TICKER", "Preferred"),
        ("+ Other", "+ Outside owners", "OtherOutside.TICKER", "MarketOutside"),
        ("− Cash", "− Cash & investments", "OtherCash.TICKER", "BridgeAssets"),
        ("= EV", "= Enterprise value", "PeerEv.TICKER", "MarketEnterprise"),
    ]);
    for (i, k) in [(2, "UnvestedShares"), (3, "OptionsOutstanding"), (4, "OptionsStrike")] {
        steps[i].3 = of(k);
    }
    rows.push(heading("From share price to value", &steps));
    rows.push(ours(&steps));
    if !others.is_empty() {
        rows.extend(theirs(&steps));
    }

    let (now, then) = if let [a, b] = interim { (a.as_str(), b.as_str()) } else { ("", "") };
    for (title, pair) in [("Twelve months: sales, EBITDA", [("Revenue", "Revenue", "Sales"), ("Ebitda", "EBITDA", "EBITDA")]), ("Twelve months: profit", [("OperatingIncome", "Operating income", "EBIT"), ("NetIncome", "Net income", "Net")])] {
        let of: Vec<Measure> = pair
            .iter()
            .flat_map(|(key, name, short)| {
                [("", "last full year", "YEAR", last), ("+ ", "this year to date", "NOW", now), ("− ", "a year earlier", "THEN", then), ("= ", "last twelve months", "LTM", "LTM")]
                    .map(|(sign, what, whose, mine)| (if sign.is_empty() { short.to_string() } else { format!("{sign}{}", if sign == "= " { "LTM" } else { "months" }) }, format!("{sign}{name}, {what}"), format!("Other{key}.TICKER {whose}"), format!("{key}.{mine}")))
            })
            .collect();
        rows.push(heading(title, &of));
        rows.push(ours(&of));
        rows.extend(theirs(&of));
    }

    if !others.is_empty() {
        let risk = all(&[("Beta", "Beta, from share prices", "OtherBeta.TICKER", "RegressionBeta"), ("Debt", "Debt ÷ equity, at market", "PeerDebtToEquity.TICKER", "DebtToEquity"), ("Without", "Beta without debt", "PeerUnlevered.TICKER", "OwnUnlevered")]);
        rows.push(heading(RISK_OF_PEERS, &risk));
        rows.push(ours(&risk));
        rows.extend(theirs(&risk));
        rows.extend(statistics(&risk).into_iter().map(|mut r| {
            // Only the last of them is of a kind that has statistics.
            r.cells[..2].fill(None);
            r
        }));
        rows.extend(unfiled(m, &others.iter().map(|p| p.ticker.as_str()).collect::<Vec<_>>()));
    }
    let mut columns = ["Market value", "Enterprise value", "Growth", "EBITDA margin"].map(String::from).to_vec();
    for year in ["LTM", ahead] {
        columns.extend(METRICS.iter().map(|x| format!("{}, {year}", x.name)));
    }
    Sheet { id: SheetId::Peers, title: "Peers", actual: 8, columns, rows, terms: 0 }
}

const FIT: &[(&str, Style)] = &[
    ("EV ÷ EBITDA against growth", Heading),
    ("FitCount", Plain),
    ("FitSlope", Plain),
    ("FitIntercept", Plain),
    ("FitR2", Ratio),
    ("FitMultiple", Plain),
    ("FitValue", Total),
];

const RATIOS: &[&str] = &[
    "Ebitda", "NetOperating", "InvestedCapital", "TaxOnProfit", "Growth", "GrossMargin", "OperatingMargin", "NetMargin", "AssetTurn", "EquityMultiplier", "ReturnOnEquity",
    "ReturnOnCapital", "NetInterestRate", "FeeRate", "CostRatio", "ProvisionRate", "ReturnOnAssets", "ReturnOnTangible", "TangibleRatio", "LoansToDeposits", "ReceivableDays", "InventoryDays", "PayableDays", "CashConversion", "Accruals", "Leverage", "Coverage",
];

/// From EBITDA to what each year is worth today. The workbook shows it where it is discounted, on the Value tab.
pub(crate) const FLOWS: &str = "Free cash flow";
/// The peers' betas. The workbook shows them with the cost of capital.
pub(crate) const RISK_OF_PEERS: &str = "Risk";

const FORECAST: &[(&str, Style)] = &[
    ("Assumptions", Heading),
    ("GrowthRate", Plain),
    ("CostOfRevenueRate", Plain),
    ("SgaRate", Plain),
    ("ResearchDevelopmentRate", Plain),
    ("OtherOperatingRate", Plain),
    ("UnusualCosts", Plain),
    ("UnusualRate", Ratio),
    ("TaxRate", Plain),
    ("CapexRate", Plain),
    ("CapexFade", Plain),
    ("DepreciationRate", Plain),
    ("DepreciationInCosts", Plain),
    ("AmortizationYearly", Plain),
    ("ReceivableDays", Plain),
    ("InventoryDays", Plain),
    ("PayableDays", Plain),
    ("StockCompRate", Plain),
    ("PayoutRate", Plain),
    ("BuybackRate", Plain),
    ("DebtRate", Plain),
    ("CashYield", Plain),
    ("Income statement", Heading),
    ("Revenue", Total),
    ("Growth", Ratio),
    ("CostOfRevenue", Plain),
    ("Sga", Plain),
    ("ResearchDevelopment", Plain),
    ("OtherOperating", Plain),
    ("ExtraDepreciation", Plain),
    ("OperatingIncome", Total),
    ("OperatingMargin", Ratio),
    ("InterestExpense", Plain),
    ("InterestIncome", Plain),
    ("OtherNonOperating", Plain),
    ("PretaxIncome", Total),
    ("IncomeTax", Plain),
    ("OtherAfterTax", Plain),
    ("MinorityIncome", Plain),
    ("NetIncome", Total),
    ("LossesBroughtForward", Ratio),
    ("Cash flow", Heading),
    ("CfNetIncome", Plain),
    ("Depreciation", Plain),
    ("StockComp", Plain),
    ("OtherOperatingCash", Plain),
    ("OperatingCash", Total),
    ("Capex", Plain),
    ("Acquisitions", Plain),
    ("OtherInvestingCash", Plain),
    ("InvestingCash", Total),
    ("Dividends", Plain),
    ("Buybacks", Plain),
    ("OtherFinancingCash", Plain),
    ("FinancingCash", Total),
    ("CurrencyEffect", Plain),
    ("NetCashChange", Total),
    ("Balance sheet", Heading),
    ("Cash", Plain),
    ("ShortInvestments", Plain),
    ("Receivables", Plain),
    ("Inventory", Plain),
    ("OtherCurrentAssets", Plain),
    ("Ppe", Plain),
    ("LeaseAssets", Plain),
    ("LongInvestments", Plain),
    ("Goodwill", Plain),
    ("Intangibles", Plain),
    ("Trademarks", Plain),
    ("OtherAssets", Plain),
    ("TotalAssets", Total),
    ("Payables", Plain),
    ("Revolver", Plain),
    ("ShortDebt", Plain),
    ("OtherCurrentLiabilities", Plain),
    ("LongDebt", Plain),
    ("LeaseLiabilities", Plain),
    ("OtherLiabilities", Plain),
    ("TotalLiabilities", Total),
    ("TemporaryEquity", Plain),
    ("ParentEquity", Plain),
    ("MinorityEquity", Plain),
    ("TotalLiabilitiesEquity", Total),
    ("BalanceCheck", Ratio),
    (FLOWS, Heading),
    ("Ebitda", Total),
    ("LessDepreciation", Plain),
    ("OperatingIncome", Total),
    ("OperatingLossesUsed", Ratio),
    ("OperatingTax", Plain),
    ("ProfitAfterTax", Total),
    ("Depreciation", Plain),
    ("Capex", Plain),
    ("WorkingChange", Plain),
    ("FreeCashFlow", Total),
    ("FlowReported", Plain),
    ("FlowAhead", Plain),
    ("WorkingSwing", Ratio),
    ("MidPoint", Ratio),
    ("DiscountFactor", Ratio),
    ("PresentValue", Total),
    ("From one cash flow to the other", Heading),
    ("AfterCapex", Plain),
    ("BridgeFinancing", Plain),
    ("BridgeStock", Plain),
    ("BridgeTiming", Plain),
    ("BridgedFlow", Total),
    ("Analysis", Heading),
    ("Ebitda", Ratio),
    ("ReturnOnCapital", Ratio),
    ("ReturnOnEquity", Ratio),
    ("CashConversion", Ratio),
    ("Leverage", Ratio),
    ("Coverage", Ratio),
    ("EarningsPerShare", Ratio),
];

const CAPITAL: &[(&str, Style)] = &[
    ("Cost of equity", Heading),
    ("RiskFree", Plain),
    ("EquityPremium", Plain),
    ("UnleveredBeta", Plain),
    ("IndustryBeta", Plain),
    ("RegressionBeta", Plain),
    ("BetaWeight", Plain),
    ("Beta", Plain),
    ("CostOfEquity", Total),
    ("FactorPremium", Ratio),
    ("FactorCostOfEquity", Ratio),
    ("Cost of debt", Heading),
    ("CoverageInterest", Plain),
    ("InterestCoverage", Plain),
    ("DebtSpread", Plain),
    ("CostOfDebt", Total),
    ("MarginalTax", Plain),
    ("Weights", Heading),
    ("Price", Plain),
    ("BasicShares", Plain),
    ("SharesNow", Plain),
    ("MarketCap", Plain),
    ("Debt", Plain),
    ("DebtToEquity", Ratio),
    ("EquityShare", Plain),
    ("WaccShift", Plain),
    ("Wacc", Total),
    ("What its peers' betas say", Heading),
    ("PeersBeta", Plain),
    ("PeersCostOfEquity", Plain),
    ("PeersWacc", Total),
    ("Funding & tax losses", Heading),
    ("MinimumCash", Plain),
    ("AverageInterest", Plain),
    ("LossLimit", Plain),
];

const VALUE: &[(&str, Style)] = &[
    ("Levers", Heading),
    ("GrowthShift", Plain),
    ("MarginShift", Plain),
    ("WaccShift", Plain),
    ("TerminalGrowth", Plain),
    ("ReturnOnNew", Plain),
    ("ReturnFloor", Plain),
    ("ReturnUsed", Ratio),
    ("TerminalTax", Plain),
    ("ExitShift", Plain),
    ("Build-up", Heading),
    ("Wacc", Plain),
    ("ValueOfForecast", Plain),
    ("ValueOfTerminal", Plain),
    ("EnterpriseValue", Total),
    ("BridgeAssets", Plain),
    ("Debt", Plain),
    ("Preferred", Plain),
    ("MinorityShare", Ratio),
    ("BridgeMinority", Plain),
    ("EquityAtBalance", Plain),
    ("EquityValue", Total),
    ("DilutedCount", Plain),
    ("ValuePerShare", Total),
    ("Price", Plain),
    ("Upside", Ratio),
    ("Cross-check", Heading),
    ("TerminalShare", Ratio),
    ("ImpliedMultiple", Ratio),
    ("MarketMultiple", Ratio),
    ("MarketPe", Ratio),
    ("ExitMultiple", Plain),
    ("ImpliedGrowth", Ratio),
    ("ExitShares", Ratio),
    ("ExitValue", Total),
];

const STUB: &[(&str, Style)] = &[
    ("Income", Heading),
    ("Revenue", Total),
    ("PartGrowth", Ratio),
    ("CostOfRevenue", Plain),
    ("Sga", Plain),
    ("ResearchDevelopment", Plain),
    ("OtherOperating", Plain),
    ("ExtraDepreciation", Plain),
    ("OperatingIncome", Total),
    ("PartMargin", Ratio),
    ("OtherCosts", Ratio),
    ("InterestExpense", Plain),
    ("InterestIncome", Plain),
    ("OtherNonOperating", Plain),
    ("PretaxIncome", Total),
    ("IncomeTax", Plain),
    ("OtherAfterTax", Plain),
    ("NetIncomeAll", Plain),
    ("MinorityIncome", Plain),
    ("NetIncome", Total),
    ("Ebitda", Ratio),
    ("Cash", Heading),
    ("CfNetIncome", Plain),
    ("Depreciation", Plain),
    ("Amortization", Ratio),
    ("StockComp", Plain),
    ("OtherOperatingCash", Plain),
    ("OperatingCash", Total),
    ("Capex", Plain),
    ("Acquisitions", Plain),
    ("OtherInvestingCash", Plain),
    ("InvestingCash", Total),
    ("CashAvailable", Ratio),
    ("Dividends", Plain),
    ("Buybacks", Plain),
    ("OtherFinancingCash", Plain),
    ("FinancingCash", Total),
    ("CurrencyEffect", Plain),
    ("NetCashChange", Total),
    ("Balances at the end of each", Heading),
    ("Cash", Plain),
    ("ShortInvestments", Plain),
    ("ShortDebt", Plain),
    ("LongDebt", Plain),
    ("Revolver", Plain),
    ("ParentEquity", Total),
];

const BANK_STUB: &[(&str, Style)] = &[
    ("Income", Heading),
    ("NetInterestIncome", Plain),
    ("Fees", Plain),
    ("Revenue", Total),
    ("PartGrowth", Ratio),
    ("BankCosts", Plain),
    ("Provision", Plain),
    ("PretaxIncome", Total),
    ("PartMargin", Ratio),
    ("OtherCosts", Ratio),
    ("IncomeTax", Plain),
    ("NetIncomeAll", Plain),
    ("MinorityIncome", Plain),
    ("NetIncome", Total),
    ("PreferredDividends", Plain),
    ("CommonIncome", Total),
    ("Balances at the end of each", Heading),
    ("Loans", Plain),
    ("TotalAssets", Total),
    ("Deposits", Plain),
    ("ParentEquity", Total),
];

const BANK_FORECAST: &[(&str, Style)] = &[
    ("Assumptions", Heading),
    ("GrowthRate", Plain),
    ("NetInterestRate", Plain),
    ("FeeRate", Plain),
    ("CostRatio", Plain),
    ("ProvisionRate", Plain),
    ("TaxRate", Plain),
    ("Income statement", Heading),
    ("NetInterestIncome", Plain),
    ("Fees", Plain),
    ("Revenue", Total),
    ("Growth", Ratio),
    ("BankCosts", Plain),
    ("Provision", Plain),
    ("PretaxIncome", Total),
    ("IncomeTax", Plain),
    ("MinorityIncome", Plain),
    ("NetIncome", Total),
    ("PreferredDividends", Plain),
    ("CommonIncome", Total),
    ("Balance sheet", Heading),
    ("Loans", Plain),
    ("TotalAssets", Total),
    ("Deposits", Plain),
    ("TotalLiabilities", Total),
    ("CommonEquity", Plain),
    ("ParentEquity", Total),
    ("MinorityEquity", Plain),
    ("BalanceCheck", Ratio),
    ("Value", Heading),
    ("IncomeReported", Plain),
    ("IncomeAhead", Plain),
    ("Distributions", Plain),
    ("ExcessReturn", Total),
    ("YearsToEnd", Ratio),
    ("PresentValue", Plain),
    ("Analysis", Heading),
    ("ReturnOnEquity", Ratio),
    ("ReturnOnTangible", Ratio),
    ("ReturnOnAssets", Ratio),
    ("TangibleRatio", Ratio),
    ("LoansToDeposits", Ratio),
    ("EarningsPerShare", Ratio),
];

const BANK_CAPITAL: &[(&str, Style)] = &[
    ("Cost of equity", Heading),
    ("RiskFree", Plain),
    ("EquityPremium", Plain),
    ("IndustryBeta", Plain),
    ("RegressionBeta", Plain),
    ("BetaWeight", Plain),
    ("Beta", Plain),
    ("CostOfEquity", Total),
    ("WaccShift", Plain),
    ("EquityRate", Total),
    ("FactorPremium", Ratio),
    ("FactorCostOfEquity", Ratio),
    ("The shares", Heading),
    ("Price", Plain),
    ("BasicShares", Plain),
    ("SharesNow", Plain),
    ("MarketCap", Plain),
    ("DividendsPaid", Plain),
    ("Capital it keeps", Heading),
    ("OpeningCommon", Plain),
    ("OpeningIntangibles", Plain),
    ("OpeningTangible", Total),
    ("CapitalShift", Plain),
    ("CapitalTarget", Plain),
    ("Balance sheet", Heading),
    ("LoanShare", Plain),
    ("DepositShare", Plain),
    ("PreferredYearly", Plain),
    ("MinorityShare", Plain),
];

const BANK_VALUE: &[(&str, Style)] = &[
    ("Levers", Heading),
    ("GrowthShift", Plain),
    ("MarginShift", Plain),
    ("WaccShift", Plain),
    ("CapitalShift", Plain),
    ("ReturnKept", Plain),
    ("NewReturnSpread", Plain),
    ("TerminalGrowth", Plain),
    ("ExitShift", Plain),
    ("Build-up", Heading),
    ("EquityRate", Plain),
    ("PreferredBook", Plain),
    ("OpeningCommon", Plain),
    ("ValueOfForecast", Plain),
    ("ValueOfTerminal", Plain),
    ("EquityAtBalance", Total),
    ("EquityValue", Total),
    ("DilutedCount", Plain),
    ("ValuePerShare", Total),
    ("Price", Plain),
    ("Upside", Ratio),
    ("Cross-check", Heading),
    ("DistributionValue", Plain),
    ("ValueCheck", Ratio),
    ("TerminalShare", Ratio),
    ("ValueToBook", Ratio),
    ("MarketToBook", Ratio),
    ("MarketToTangible", Ratio),
    ("MarketPe", Ratio),
    ("ImpliedReturn", Ratio),
    ("ExitMultiple", Plain),
    ("ExitShares", Ratio),
    ("ExitValue", Total),
];

const RISK: &[(&str, Style)] = &[
    ("How much each can vary", Heading),
    ("RiskGrowth", Plain),
    ("RiskMargin", Plain),
    ("RiskKeep", Plain),
    ("RiskLink", Plain),
    ("RiskRate", Plain),
    ("RiskTerminal", Plain),
];

const LUCK: &[(&str, Style)] = &[("Shocks, drawn at random", Heading), ("GrowthShock", Plain), ("MarginShock", Plain)];

const OPTIONS: &[(&str, Style)] = &[
    ("The business", Heading),
    ("EnterpriseValue", Plain),
    ("ShareVolatility", Plain),
    ("OptionVolatility", Plain),
    ("OptionPayout", Plain),
    ("OptionRate", Plain),
    ("OptionYears", Plain),
    ("Expanding it", Heading),
    ("ExpandShare", Plain),
    ("ExpandPrice", Plain),
    ("ExpandCost", Total),
    ("Closing it", Heading),
    ("SellReceivables", Plain),
    ("SellInventory", Plain),
    ("SellFixed", Plain),
    ("SaleValue", Total),
    ("A new project", Heading),
    ("ProjectCost", Plain),
    ("ProjectReturn", Plain),
    ("ProjectValue", Total),
    ("ProjectPayout", Plain),
];
