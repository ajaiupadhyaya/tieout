//! Which cells appear on which screen, in what order. No drawing.

use tieout_data::{Line, Section};
use tieout_engine::{CellId, Kind, Model};

use crate::comps::{METRICS, STATISTICS};
use crate::range::METHODS;
use crate::party::Party;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SheetId {
    Filings,
    Forecast,
    Capital,
    Value,
    Peers,
    Buyout,
    Merger,
    Range,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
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
            rows.push(Row { label: key.into(), style, cells: vec![] });
            continue;
        }
        let cells: Vec<_> = columns.iter().map(|p| m.find(&format!("{key}.{p}"))).collect();
        // Prefer the forecast's wording, which is the more specific of the two.
        let Some(&c) = cells.iter().rev().flatten().next() else { continue };
        rows.push(Row { label: m.cell(c).label.clone(), style, cells });
    }
    // A heading with nothing under it says nothing.
    let keep: Vec<bool> = (0..rows.len()).map(|i| rows[i].style != Heading || rows.get(i + 1).is_some_and(|r| r.style != Heading)).collect();
    let mut k = keep.into_iter();
    rows.retain(|_| k.next().unwrap());
    rows
}

fn list(m: &Model, spec: &[(&str, Style)]) -> Vec<Row> {
    spec.iter()
        .filter_map(|&(key, style)| {
            if style == Heading {
                return Some(Row { label: key.into(), style, cells: vec![] });
            }
            let c = m.find(key)?;
            Some(Row { label: m.cell(c).label.clone(), style, cells: vec![Some(c)] })
        })
        .collect()
}

pub(crate) fn sheets(m: &Model, actual: &[String], interim: &[String], forecast: &[String], ticker: &str, others: &[Party], buyout: &[String], merger: &[String], target: Option<&str>) -> Vec<Sheet> {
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
    let plan = Sheet { id: SheetId::Forecast, title: "Forecast", rows: table(m, &columns, FORECAST), actual: shown.len(), columns, terms: 0 };
    let capital = Sheet { id: SheetId::Capital, title: "Capital", columns: vec![], actual: 0, rows: list(m, CAPITAL), terms: usize::MAX };
    let value = Sheet { id: SheetId::Value, title: "Value", columns: vec![], actual: 0, rows: list(m, VALUE), terms: usize::MAX };
    vec![filings, plan, capital, value, peers(m, ticker, others, buyout.get(1).map_or("", |s| s)), deal(m, SheetId::Buyout, "LBO", 1, buyout, BUYOUT, SCHEDULE, None), deal(m, SheetId::Merger, "Merger", 0, merger, MERGER, COMBINED, target), range(m)]
}

/// One row per method of valuing the shares, in the order they are drawn.
fn range(m: &Model) -> Sheet {
    let rows = METHODS
        .iter()
        .map(|(label, keys, _)| Row { label: label.to_string(), style: Plain, cells: keys.iter().map(|k| m.find(k)).collect() })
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
        if c.kind == Kind::Input && c.key.starts_with("Other") && whose.split(' ').next().is_some_and(|t| tickers.contains(&t)) {
            rows.push(Row { label: format!("{} {whose}", c.label), style: Plain, cells: vec![Some(id)] });
        }
    }
    if !rows.is_empty() {
        rows.insert(0, Row { label: "Not filed: type these".into(), style: Heading, cells: vec![] });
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
    ("Amortize", Plain),
    ("Sweep", Plain),
    ("RevolverTurns", Plain),
    ("RevolverFee", Plain),
    ("DebtFee", Plain),
    ("AdviceFee", Plain),
    ("CovenantCushion", Plain),
    ("CoverageCovenant", Plain),
    ("Uses", Heading),
    ("OfferEquity", Plain),
    ("Refinanced", Plain),
    ("FinancingFees", Plain),
    ("AdvicePaid", Plain),
    ("UsesTotal", Total),
    ("Sources", Heading),
    ("NewDebt", Plain),
    ("CashFromBalance", Plain),
    ("SponsorEquity", Plain),
    ("SourcesTotal", Total),
    ("Return", Heading),
    ("SponsorIrr", Total),
    ("SponsorMultiple", Plain),
    ("BuyoutGain", Plain),
    ("FromGrowth", Ratio),
    ("FromMultiple", Ratio),
    ("FromDebt", Ratio),
    ("FromFees", Ratio),
    ("FromOutside", Ratio),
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
    ("Paid with", Heading),
    ("StockShare", Plain),
    ("CashUsed", Plain),
    ("DealFee", Plain),
    ("BorrowSpread", Plain),
    ("StockPaid", Plain),
    ("CashPaid", Plain),
    ("MergerDebt", Plain),
    ("NewShares", Plain),
    ("ExchangeRatio", Ratio),
    ("HoldersShare", Ratio),
    ("Allocation", Heading),
    ("WriteUp", Plain),
    ("WriteUpLife", Plain),
    ("WriteUpAmount", Plain),
    ("MergerDeferredTax", Plain),
    ("MergerGoodwill", Plain),
    ("Savings", Heading),
    ("Synergies", Plain),
    ("IntegrationCost", Plain),
    ("TargetShift", Plain),
    ("Who brings what", Heading),
    ("ContributionRevenue", Plain),
    ("ContributionEbitda", Plain),
    ("ContributionNetIncome", Plain),
    ("ContributionCap", Plain),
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
    ("Debt", Heading),
    ("BuyoutRevolver", Plain),
    ("TermLoan", Plain),
    ("PikNotes", Plain),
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
    ("Moic", Plain),
    ("Irr", Total),
];

/// One column per measure; one row per company, statistic or implied value.
fn peers(m: &Model, ticker: &str, others: &[Party], ahead: &str) -> Sheet {
    let measures: Vec<String> = ["Cap", "Ev", "Growth", "Margin"]
        .iter()
        .map(|s| s.to_string())
        .chain(["", "Ahead"].iter().flat_map(|a| METRICS.iter().map(move |x| format!("{}{a}", x.key))))
        .collect();
    let across = |label: String, style, key: &dyn Fn(&str) -> String| Row { label, style, cells: measures.iter().map(|k| m.find(&key(k))).collect() };
    let heading = |s: &str| Row { label: s.into(), style: Heading, cells: vec![] };
    let own = |k: &str| match k {
        "Cap" => "MarketCap".to_string(),
        "Ev" => "MarketEnterprise".into(),
        _ => format!("Own{k}"),
    };
    let mut rows = vec![heading("This company"), across(ticker.into(), Total, &own)];
    if !others.is_empty() {
        rows.push(heading("Peers"));
        rows.extend(others.iter().map(|p| across(format!("{} {}", p.ticker, p.name), Plain, &|k| format!("Peer{k}.{}", p.ticker))));
        rows.push(heading("Of the peers"));
        rows.extend(STATISTICS.iter().map(|(s, name)| across(name.to_string(), if *s == "Median" { Total } else { Ratio }, &|k| format!("Stat{s}.{k}"))));
        rows.push(heading("Value per share at"));
        rows.extend([("High", "75th percentile", Plain), ("Mid", "Median", Total), ("Low", "25th percentile", Plain)].map(|(s, name, style)| across(name.into(), style, &|k| format!("Comps{s}.{k}"))));
        rows.extend(list(m, FIT));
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
    "Growth", "GrossMargin", "OperatingMargin", "NetMargin", "AssetTurn", "EquityMultiplier", "ReturnOnEquity",
    "ReturnOnCapital", "ReceivableDays", "InventoryDays", "PayableDays", "CashConversion", "Accruals", "Leverage", "Coverage",
];

const FORECAST: &[(&str, Style)] = &[
    ("Assumptions", Heading),
    ("GrowthRate", Plain),
    ("CostOfRevenueRate", Plain),
    ("SgaRate", Plain),
    ("ResearchDevelopmentRate", Plain),
    ("OtherOperatingRate", Plain),
    ("TaxRate", Plain),
    ("CapexRate", Plain),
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
    ("InvestingCash", Total),
    ("Dividends", Plain),
    ("Buybacks", Plain),
    ("OtherFinancingCash", Plain),
    ("FinancingCash", Total),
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
    ("Free cash flow", Heading),
    ("OperatingIncome", Plain),
    ("OperatingLossesUsed", Ratio),
    ("OperatingTax", Plain),
    ("FreeCashFlow", Total),
    ("FlowReported", Plain),
    ("FlowAhead", Plain),
    ("PresentValue", Plain),
    ("Analysis", Heading),
    ("Ebitda", Ratio),
    ("ReturnOnCapital", Ratio),
    ("ReturnOnEquity", Ratio),
    ("CashConversion", Ratio),
    ("Leverage", Ratio),
    ("Coverage", Ratio),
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
    ("MarketCap", Plain),
    ("Debt", Plain),
    ("DebtToEquity", Ratio),
    ("EquityShare", Plain),
    ("WaccShift", Plain),
    ("Wacc", Total),
    ("Funding", Heading),
    ("MinimumCash", Plain),
];

const VALUE: &[(&str, Style)] = &[
    ("Levers", Heading),
    ("GrowthShift", Plain),
    ("MarginShift", Plain),
    ("WaccShift", Plain),
    ("TerminalGrowth", Plain),
    ("ReturnOnNew", Plain),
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
    ("ExitValue", Total),
];
