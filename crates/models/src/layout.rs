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

pub(crate) fn sheets(m: &Model, actual: &[String], interim: &[String], forecast: &[String], ticker: &str, others: &[Party], buyout: &[String], merger: &[String], credit: Option<&[String]>, target: Option<&str>) -> Vec<Sheet> {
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
    let capital = Sheet { id: SheetId::Capital, title: "Capital", columns: vec![], actual: 0, rows: list(m, rates), terms: usize::MAX };
    let value = Sheet { id: SheetId::Value, title: "Value", columns: vec![], actual: 0, rows: list(m, worth), terms: usize::MAX };
    let risk = deal(m, SheetId::Risk, "Risk", 0, forecast, RISK, LUCK, None);
    let hindcast = Sheet { id: SheetId::Hindcast, title: "Hindcast", columns: vec![], actual: 0, rows: vec![], terms: 0 };
    if bank {
        return vec![filings, plan, capital, value, risk, hindcast];
    }
    let options = Sheet { id: SheetId::Options, title: "Options", columns: vec![], actual: 0, rows: list(m, OPTIONS), terms: usize::MAX };
    let years = credit.map_or(vec![], |past| past.iter().chain(forecast).cloned().collect::<Vec<_>>());
    let lending = deal(m, SheetId::Credit, "Credit", credit.map_or(0, |past| past.len()), &years, CREDIT, LENDING, None);
    vec![filings, plan, capital, value, peers(m, ticker, others, buyout.get(1).map_or("", |s| s)), deal(m, SheetId::Buyout, "LBO", 1, buyout, BUYOUT, SCHEDULE, None), deal(m, SheetId::Merger, "Merger", 0, merger, MERGER, COMBINED, target), range(m), lending, risk, options, hindcast]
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
        if c.kind == Kind::Input && c.key.starts_with("Other") && tickers.iter().any(|t| whose.strip_prefix(t).is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))) {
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
    ("FundingBasis", Plain),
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
    ("WorstLeverageRoom", Ratio),
    ("FirstLeverageBreach", Plain),
    ("WorstCoverageRoom", Ratio),
    ("FirstCoverageBreach", Plain),
    ("FundingShortfall", Plain),
    ("FirstFundingBreach", Plain),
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
    ("Debt", Heading),
    ("RequiredRevolver", Plain),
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
    "Ebitda", "NetOperating", "InvestedCapital", "TaxOnProfit", "Growth", "GrossMargin", "OperatingMargin", "NetMargin", "AssetTurn", "EquityMultiplier", "ReturnOnEquity",
    "ReturnOnCapital", "NetInterestRate", "FeeRate", "CostRatio", "ProvisionRate", "ReturnOnAssets", "ReturnOnTangible", "TangibleRatio", "LoansToDeposits", "ReceivableDays", "InventoryDays", "PayableDays", "CashConversion", "Accruals", "Leverage", "Coverage",
];

const FORECAST: &[(&str, Style)] = &[
    ("Assumptions", Heading),
    ("GrowthRate", Plain),
    ("DefaultGrowth", Plain),
    ("EffectiveGrowthRate", Total),
    ("Volume", Plain),
    ("PriceMix", Plain),
    ("Currency", Plain),
    ("Portfolio", Plain),
    ("OperatingDrivers", Ratio),
    ("OpenGrowth", Ratio),
    ("CostAdjustment", Plain),
    ("CostOfRevenueRate", Plain),
    ("SgaRate", Plain),
    ("ResearchDevelopmentRate", Plain),
    ("OtherOperatingRate", Plain),
    ("EffectiveCostOfRevenueRate", Ratio),
    ("EffectiveSgaRate", Ratio),
    ("EffectiveResearchDevelopmentRate", Ratio),
    ("EffectiveOtherOperatingRate", Ratio),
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
    ("DebtGrowth", Plain),
    ("DebtRate", Plain),
    ("CashYield", Plain),
    ("Reported and remaining periods", Heading),
    ("PriorOpenSales", Plain),
    ("ReportedSales", Plain),
    ("OpenSales", Plain),
    ("ReportedEbit", Plain),
    ("OpenEbit", Plain),
    ("OpenMargin", Ratio),
    ("AwardShares", Plain),
    ("RepurchasePrice", Plain),
    ("ClosingShares", Plain),
    ("WeightedShares", Plain),
    ("WeightedEps", Total),
    ("OperatingViolation", Plain),
    ("OpenIncome", Plain),
    ("OpenWorking", Plain),
    ("PlannedDebtChange", Plain),
    ("EquityBridge", Plain),
    ("Income statement", Heading),
    ("Revenue", Total),
    ("Growth", Ratio),
    ("CostOfRevenue", Plain),
    ("Sga", Plain),
    ("ResearchDevelopment", Plain),
    ("OtherOperating", Plain),
    ("FiledCostBridge", Plain),
    ("ExtraDepreciation", Plain),
    ("OperatingIncome", Total),
    ("OperatingMargin", Ratio),
    ("InterestExpense", Plain),
    ("InterestIncome", Plain),
    ("OtherNonOperating", Plain),
    ("OtherIncomeFull", Plain),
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
    ("CashBridge", Plain),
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
    ("Free cash flow", Heading),
    ("OperatingIncome", Plain),
    ("OperatingLossesUsed", Ratio),
    ("OperatingTax", Plain),
    ("FreeCashFlow", Total),
    ("FlowReported", Plain),
    ("FlowAhead", Plain),
    ("MidPoint", Ratio),
    ("PresentValue", Plain),
    ("Analysis", Heading),
    ("Ebitda", Ratio),
    ("ReturnOnCapital", Ratio),
    ("ReturnOnEquity", Ratio),
    ("CashConversion", Ratio),
    ("Leverage", Ratio),
    ("Coverage", Ratio),
    ("EarningsPerShare", Ratio),
    ("SharesClosing", Plain),
    ("WeightedShares", Plain),
    ("WeightedEps", Ratio),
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
    ("Funding & tax losses", Heading),
    ("MinimumCash", Plain),
    ("RepurchasePremium", Plain),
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
    ("ReturnFade", Plain),
    ("TerminalReturn", Total),
    ("NormalizedMultiple", Plain),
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
    ("NormalizedTerminal", Plain),
    ("NormalizedValue", Total),
    ("ExitEquityNow", Plain),
    ("ExitOptionShares", Plain),
    ("ExitDilutedCount", Plain),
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
    ("SharesClosing", Plain),
    ("WeightedShares", Plain),
    ("WeightedEps", Ratio),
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
    ("ExitValue", Total),
    ("NormalizedTerminal", Plain),
    ("NormalizedValue", Total),
    ("ExitEquityNow", Plain),
    ("ExitOptionShares", Plain),
    ("ExitDilutedCount", Plain),
];

const RISK: &[(&str, Style)] = &[
    ("How much each can vary", Heading),
    ("RiskGrowth", Plain),
    ("RiskMargin", Plain),
    ("RiskKeep", Plain),
    ("RiskLink", Plain),
    ("RiskRate", Plain),
    ("RiskTerminal", Plain),
    ("RiskLeft", Plain),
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
    ("SupplierClaim", Plain),
    ("SaleValue", Total),
    ("A new project", Heading),
    ("ProjectCost", Plain),
    ("ProjectReturn", Plain),
    ("ProjectValue", Total),
    ("ProjectPayout", Plain),
];
