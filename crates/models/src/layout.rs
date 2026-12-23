//! Which cells appear on which screen, in what order. No drawing.

use tieout_data::{Line, Section};
use tieout_engine::{CellId, Model};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SheetId {
    Filings,
    Forecast,
    Capital,
    Value,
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

pub(crate) fn sheets(m: &Model, actual: &[String], interim: &[String], forecast: &[String]) -> Vec<Sheet> {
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
    let filings = Sheet { id: SheetId::Filings, title: "Filings", rows: table(m, &columns, &filed), actual: columns.len(), columns };
    if forecast.is_empty() {
        return vec![filings];
    }

    let shown = &actual[actual.len().saturating_sub(3)..];
    let mut columns = shown.to_vec();
    columns.extend_from_slice(forecast);
    let plan = Sheet { id: SheetId::Forecast, title: "Forecast", rows: table(m, &columns, FORECAST), actual: shown.len(), columns };
    let capital = Sheet { id: SheetId::Capital, title: "Capital", columns: vec![], actual: 0, rows: list(m, CAPITAL) };
    let value = Sheet { id: SheetId::Value, title: "Value", columns: vec![], actual: 0, rows: list(m, VALUE) };
    vec![filings, plan, capital, value]
}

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
