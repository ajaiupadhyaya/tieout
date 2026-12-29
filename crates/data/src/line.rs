#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Section {
    Income,
    Assets,
    Liabilities,
    CashFlow,
    Memo,
}

macro_rules! lines {
    ($($name:ident $section:ident $label:literal $kind:ident;)*) => {
        /// A line of the standard statements.
        #[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
        pub enum Line { $($name),* }
        impl Line {
            pub const ALL: &'static [Line] = &[$(Line::$name),*];
            pub fn label(self) -> &'static str { match self { $(Line::$name => $label),* } }
            pub fn section(self) -> Section { match self { $(Line::$name => Section::$section),* } }
            /// A subtotal or total, as opposed to an ordinary line.
            pub fn is_total(self) -> bool { match self { $(Line::$name => lines!(@$kind)),* } }
            /// Stable name used in keys and exports.
            pub fn key(self) -> &'static str { match self { $(Line::$name => stringify!($name)),* } }
        }
    };
    (@total) => { true };
    (@line) => { false };
}

lines! {
    InterestEarned Income "Interest income" line;
    InterestPaid Income "Interest expense" line;
    NetInterestIncome Income "Net interest income" total;
    Fees Income "Fees, trading & other income" line;
    Revenue Income "Revenue" total;
    BankCosts Income "Operating costs" line;
    Provision Income "Provision for credit losses" line;
    CostOfRevenue Income "Cost of revenue" line;
    Sga Income "Selling, general & admin" line;
    ResearchDevelopment Income "Research & development" line;
    OtherOperating Income "Other operating costs" line;
    OperatingIncome Income "Operating income" total;
    InterestExpense Income "Interest expense" line;
    OtherNonOperating Income "Other income, net" line;
    PretaxIncome Income "Pre-tax income" total;
    IncomeTax Income "Income tax" line;
    OtherAfterTax Income "Equity affiliates & discontinued" line;
    NetIncomeAll Income "Net income incl. minorities" total;
    MinorityIncome Income "Minority interest" line;
    NetIncome Income "Net income" total;
    PreferredDividends Income "Preferred dividends" line;
    DilutedEps Income "Diluted earnings per share" line;
    DilutedShares Income "Diluted shares" line;

    Cash Assets "Cash & equivalents" line;
    Securities Assets "Debt securities" line;
    Loans Assets "Loans, after allowance" line;
    ShortInvestments Assets "Short-term investments" line;
    Receivables Assets "Receivables" line;
    Inventory Assets "Inventory" line;
    OtherCurrentAssets Assets "Other current assets" line;
    CurrentAssets Assets "Current assets" total;
    Ppe Assets "Property, plant & equipment" line;
    LeaseAssets Assets "Operating lease assets" line;
    LongInvestments Assets "Long-term investments" line;
    Goodwill Assets "Goodwill" line;
    Intangibles Assets "Intangibles" line;
    Trademarks Assets "Indefinite-lived trademarks" line;
    OtherAssets Assets "Other assets" line;
    TotalAssets Assets "Total assets" total;

    Deposits Liabilities "Deposits" line;
    Payables Liabilities "Trade payables" line;
    ShortDebt Liabilities "Short-term & current debt" line;
    OtherCurrentLiabilities Liabilities "Other current liabilities" line;
    CurrentLiabilities Liabilities "Current liabilities" total;
    LongDebt Liabilities "Long-term debt" line;
    LeaseLiabilities Liabilities "Operating leases, long-term" line;
    OtherLiabilities Liabilities "Other liabilities" line;
    TotalLiabilities Liabilities "Total liabilities" total;
    TemporaryEquity Liabilities "Redeemable interests" line;
    ParentEquity Liabilities "Shareholders' equity" line;
    MinorityEquity Liabilities "Minority interests" line;
    TotalLiabilitiesEquity Liabilities "Total liabilities & equity" total;

    CfNetIncome CashFlow "Net income incl. minorities" line;
    Depreciation CashFlow "Depreciation & amortization" line;
    StockComp CashFlow "Stock compensation" line;
    OtherOperatingCash CashFlow "Working capital & other" line;
    OperatingCash CashFlow "Cash from operations" total;
    Capex CashFlow "Capital expenditure" line;
    Acquisitions CashFlow "Acquisitions" line;
    OtherInvestingCash CashFlow "Other investing" line;
    InvestingCash CashFlow "Cash from investing" total;
    Dividends CashFlow "Dividends" line;
    Buybacks CashFlow "Share repurchases" line;
    OtherFinancingCash CashFlow "Debt & other financing" line;
    FinancingCash CashFlow "Cash from financing" total;
    CurrencyEffect CashFlow "Currency effect" line;
    NetCashChange CashFlow "Net change in cash" total;

    PreferredEquity Memo "Preferred stock" line;
    PayablesAccrued Memo "Payables including accruals" line;
    DeferredAssets Memo "Deferred tax assets, net" line;
    DeferredLiabilities Memo "Deferred tax liabilities, net" line;
    RetainedEarnings Memo "Retained earnings" line;
    FinanceLeases Memo "Finance leases" line;
    Amortization Memo "Amortization of intangibles" line;
    InterestIncome Memo "Interest income" line;
    RestrictedCashTotal Memo "Cash incl. restricted" line;
    SharesOutstanding Memo "Shares outstanding" line;
    OptionsOutstanding Memo "Options outstanding" line;
    OptionsStrike Memo "Average option strike" line;
    UnvestedShares Memo "Unvested share awards" line;
}

impl Line {
    /// Whether this line belongs on the statements of a bank, or of any other company.
    pub fn applies(self, bank: bool) -> bool {
        use Line::*;
        match self {
            InterestEarned | InterestPaid | NetInterestIncome | Fees | BankCosts | Provision | PreferredDividends | Securities | Loans | Deposits
            | PreferredEquity => bank,
            CostOfRevenue | Sga | ResearchDevelopment | OtherOperating | OperatingIncome | InterestExpense | OtherNonOperating | ShortInvestments
            | Receivables | Inventory | OtherCurrentAssets | CurrentAssets | LeaseAssets | LongInvestments | Payables | OtherCurrentLiabilities
            | CurrentLiabilities | LeaseLiabilities | FinanceLeases | InterestIncome => !bank,
            _ => true,
        }
    }
}
