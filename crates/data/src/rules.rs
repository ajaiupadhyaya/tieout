//! Which reported tags make up each line, in order of preference.

use crate::line::Line;

/// First tag that has a value wins.
pub(crate) type Any = &'static [&'static str];

pub(crate) enum Rule {
    Tag(Any),
    /// Sum of whichever parts exist; absent if none do.
    Sum(&'static [Any]),
    /// Sum of parts that only make sense together; absent unless all exist.
    All(&'static [Any]),
}
use Rule::*;

pub(crate) const PRETAX: Any = &[
    "IncomeLossFromContinuingOperationsBeforeIncomeTaxesExtraordinaryItemsNoncontrollingInterest",
    "IncomeLossFromContinuingOperationsBeforeIncomeTaxesMinorityInterestAndIncomeLossFromEquityMethodInvestments",
];

/// What suppliers are owed together with accrued costs, which some filers give instead of the first alone.
pub(crate) const BROAD_PAYABLES: &str = "AccountsPayableAndAccruedLiabilitiesCurrent";
/// A total that already holds the intangibles that are never written off.
pub(crate) const ALL_INTANGIBLES: &str = "IntangibleAssetsNetExcludingGoodwill";

/// Alternatives are tried in order until one yields a value.
pub(crate) fn rules(l: Line) -> &'static [Rule] {
    match l {
        Line::Revenue => &[Tag(&[
            "Revenues",
            "RevenueFromContractWithCustomerExcludingAssessedTax",
            "SalesRevenueNet",
            "RevenueFromContractWithCustomerIncludingAssessedTax",
            "SalesRevenueGoodsNet",
        ])],
        Line::CostOfRevenue => &[Tag(&[
            "CostOfRevenue",
            "CostOfGoodsAndServicesSold",
            "CostOfGoodsSold",
            "CostOfGoodsAndServiceExcludingDepreciationDepletionAndAmortization",
        ])],
        Line::Sga => &[
            Tag(&["SellingGeneralAndAdministrativeExpense"]),
            Sum(&[&["SellingAndMarketingExpense", "MarketingExpense"], &["GeneralAndAdministrativeExpense"]]),
        ],
        Line::ResearchDevelopment => &[Tag(&[
            "ResearchAndDevelopmentExpense",
            "ResearchAndDevelopmentExpenseExcludingAcquiredInProcessCost",
            "ResearchAndDevelopmentExpenseSoftwareExcludingAcquiredInProcessCost",
        ])],
        Line::OperatingIncome => &[Tag(&["OperatingIncomeLoss"])],
        Line::InterestExpense => &[Tag(&[
            "InterestExpense",
            "InterestExpenseNonoperating",
            "InterestExpenseDebt",
            "InterestAndDebtExpense",
            "InterestPaidNet",
            "InterestPaid",
        ])],
        Line::PretaxIncome => &[Tag(PRETAX)],
        Line::IncomeTax => &[Tag(&["IncomeTaxExpenseBenefit"])],
        Line::NetIncomeAll | Line::CfNetIncome => &[Tag(&["ProfitLoss", "NetIncomeLoss"])],
        Line::NetIncome => &[Tag(&["NetIncomeLoss"])],
        Line::MinorityIncome => &[Tag(&["NetIncomeLossAttributableToNoncontrollingInterest"])],
        Line::DilutedEps => &[Tag(&["EarningsPerShareDiluted", "EarningsPerShareBasicAndDiluted"])],
        Line::DilutedShares => &[Tag(&[
            "WeightedAverageNumberOfDilutedSharesOutstanding",
            "WeightedAverageNumberOfShareOutstandingBasicAndDiluted",
            "WeightedAverageNumberOfSharesOutstandingBasic",
        ])],

        Line::Cash => &[Tag(&["CashAndCashEquivalentsAtCarryingValue", "Cash", "CashCashEquivalentsAndShortTermInvestments"])],
        Line::ShortInvestments => &[
            // Coca-Cola shows these as two lines. Alone, the second tag can include long-term holdings.
            All(&[&["OtherShortTermInvestments"], &["MarketableSecurities"]]),
            Tag(&["MarketableSecuritiesCurrent", "ShortTermInvestments", "OtherShortTermInvestments"]),
            // Only part of the line at filers such as Pfizer, so last.
            Tag(&["AvailableForSaleSecuritiesDebtSecuritiesCurrent", "AvailableForSaleSecuritiesCurrent"]),
        ],
        Line::Receivables => &[Tag(&[
            "AccountsReceivableNetCurrent",
            "ReceivablesNetCurrent",
            "AccountsNotesAndLoansReceivableNetCurrent",
        ])],
        Line::Inventory => &[Tag(&["InventoryNet", "InventoryNetOfAllowancesCustomerAdvancesAndProgressBillings"])],
        Line::CurrentAssets => &[Tag(&["AssetsCurrent"])],
        Line::Ppe => &[Tag(&[
            "PropertyPlantAndEquipmentNet",
            "PropertyPlantAndEquipmentAndFinanceLeaseRightOfUseAssetAfterAccumulatedDepreciationAndAmortization",
        ])],
        Line::LeaseAssets => &[Tag(&["OperatingLeaseRightOfUseAsset"])],
        Line::LongInvestments => &[
            Tag(&["MarketableSecuritiesNoncurrent", "LongTermInvestments", "AvailableForSaleSecuritiesDebtSecuritiesNoncurrent"]),
            Sum(&[&["EquityMethodInvestments"], &["OtherLongTermInvestments"]]),
        ],
        Line::Goodwill => &[Tag(&["Goodwill"])],
        Line::Intangibles => &[Tag(&["IntangibleAssetsNetExcludingGoodwill", "FiniteLivedIntangibleAssetsNet"])],
        // Only where no total of intangibles contains them; see `resolve`.
        Line::Trademarks => &[Tag(&["IndefiniteLivedTrademarks", "IndefiniteLivedIntangibleAssetsExcludingGoodwill"])],
        Line::TotalAssets => &[Tag(&["Assets"])],

        Line::Payables => &[Tag(&[
            "AccountsPayableCurrent",
            "AccountsPayableTradeCurrent",
            BROAD_PAYABLES,
        ])],
        Line::ShortDebt => &[
            Tag(&["DebtCurrent"]),
            Sum(&[
                &["ShortTermBorrowings", "CommercialPaper", "LoansAndNotesPayableCurrent", "NotesPayableCurrent", "NotesAndLoansPayable"],
                &["LongTermDebtAndCapitalLeaseObligationsCurrent", "LongTermDebtCurrent"],
            ]),
        ],
        Line::CurrentLiabilities => &[Tag(&["LiabilitiesCurrent"])],
        Line::LongDebt => &[Tag(&[
            "LongTermDebtAndCapitalLeaseObligations",
            "LongTermDebtNoncurrent",
        ])],
        Line::LeaseLiabilities => &[Tag(&["OperatingLeaseLiabilityNoncurrent"])],
        Line::TotalLiabilities => &[Tag(&["Liabilities"])],
        Line::TemporaryEquity => &[Tag(&[
            "TemporaryEquityCarryingAmountIncludingPortionAttributableToNoncontrollingInterests",
            "RedeemableNoncontrollingInterestEquityCarryingAmount",
            "TemporaryEquityCarryingAmountAttributableToParent",
        ])],
        Line::ParentEquity => &[Tag(&["StockholdersEquity"])],
        Line::MinorityEquity => &[Tag(&["MinorityInterest"])],

        Line::Depreciation => &[
            Tag(&[
                "DepreciationDepletionAndAmortization",
                "DepreciationAmortizationAndAccretionNet",
                "DepreciationAndAmortization",
                "DepreciationAmortizationAndOther",
            ]),
            Sum(&[&["Depreciation"], &["AmortizationOfIntangibleAssets", "AdjustmentForAmortization"]]),
        ],
        Line::StockComp => &[Tag(&["ShareBasedCompensation", "AllocatedShareBasedCompensationExpense"])],
        Line::OperatingCash => &[Tag(&[
            "NetCashProvidedByUsedInOperatingActivities",
            "NetCashProvidedByUsedInOperatingActivitiesContinuingOperations",
        ])],
        Line::Capex => &[Tag(&[
            "PaymentsToAcquirePropertyPlantAndEquipment",
            "PaymentsToAcquireProductiveAssets",
            "PaymentsForCapitalImprovements",
            "PaymentsToAcquireOtherPropertyPlantAndEquipment",
        ])],
        Line::Acquisitions => &[Tag(&[
            "PaymentsToAcquireBusinessesNetOfCashAcquired",
            "PaymentsToAcquireBusinessesAndInterestInAffiliates",
        ])],
        Line::InvestingCash => &[Tag(&["NetCashProvidedByUsedInInvestingActivities"])],
        Line::Dividends => &[Tag(&["PaymentsOfDividendsCommonStock", "PaymentsOfDividends"])],
        Line::Buybacks => &[Tag(&["PaymentsForRepurchaseOfCommonStock", "PaymentsForRepurchaseOfEquity"])],
        Line::FinancingCash => &[Tag(&["NetCashProvidedByUsedInFinancingActivities"])],
        Line::CurrencyEffect => &[Tag(&[
            "EffectOfExchangeRateOnCashCashEquivalentsRestrictedCashAndRestrictedCashEquivalents",
            "EffectOfExchangeRateOnCashCashEquivalentsRestrictedCashAndRestrictedCashEquivalentsIncludingDisposalGroupAndDiscontinuedOperations",
            "EffectOfExchangeRateOnCashAndCashEquivalents",
        ])],
        Line::NetCashChange => &[Tag(&[
            "CashCashEquivalentsRestrictedCashAndRestrictedCashEquivalentsPeriodIncreaseDecreaseIncludingExchangeRateEffect",
            "CashAndCashEquivalentsPeriodIncreaseDecrease",
        ])],

        Line::RetainedEarnings => &[Tag(&["RetainedEarningsAccumulatedDeficit"])],
        Line::FinanceLeases => &[
            Tag(&["FinanceLeaseLiability"]),
            Sum(&[&["FinanceLeaseLiabilityCurrent"], &["FinanceLeaseLiabilityNoncurrent"]]),
        ],
        Line::Amortization => &[Tag(&["AmortizationOfIntangibleAssets", "AdjustmentForAmortization"])],
        Line::InterestIncome => &[Tag(&["InvestmentIncomeInterest", "InvestmentIncomeInterestAndDividend", "InterestIncomeOther"])],
        Line::RestrictedCashTotal => &[Tag(&["CashCashEquivalentsRestrictedCashAndRestrictedCashEquivalents"])],
        Line::OptionsOutstanding => &[Tag(&["ShareBasedCompensationArrangementByShareBasedPaymentAwardOptionsOutstandingNumber"])],
        Line::OptionsStrike => {
            &[Tag(&["ShareBasedCompensationArrangementByShareBasedPaymentAwardOptionsOutstandingWeightedAverageExercisePrice"])]
        }
        Line::UnvestedShares => {
            &[Tag(&["ShareBasedCompensationArrangementByShareBasedPaymentAwardEquityInstrumentsOtherThanOptionsNonvestedNumber"])]
        }
        Line::InterestEarned => &[Tag(&["InterestAndDividendIncomeOperating", "InterestIncomeOperating"])],
        Line::NetInterestIncome => &[Tag(&["InterestIncomeExpenseNet"])],
        Line::BankCosts => &[Tag(&["NoninterestExpense"])],
        Line::PreferredDividends => &[Tag(&[
            "DividendsPreferredStock",
            "PreferredStockDividendsIncomeStatementImpact",
            "PreferredStockDividendsAndOtherAdjustments",
            "DividendsPreferredStockCash",
        ])],
        Line::Securities => &[Sum(&[
            &["DebtSecuritiesAvailableForSaleExcludingAccruedInterest", "AvailableForSaleSecuritiesDebtSecurities", "AvailableForSaleSecurities"],
            &["DebtSecuritiesHeldToMaturityExcludingAccruedInterestAfterAllowanceForCreditLoss", "HeldToMaturitySecurities"],
        ])],
        Line::Loans => &[Tag(&[
            "FinancingReceivableExcludingAccruedInterestAfterAllowanceForCreditLoss",
            "LoansAndLeasesReceivableNetReportedAmount",
            "LoansReceivableNet",
            "NotesReceivableNet",
        ])],
        Line::Deposits => &[Tag(&["Deposits"])],
        Line::PreferredEquity => &[Tag(&[
            "PreferredStockIncludingAdditionalPaidInCapitalNetOfDiscount",
            "PreferredStockIncludingAdditionalPaidInCapital",
            "PreferredStockValue",
        ])],
        // Computed, or handled where the period matters.
        Line::InterestPaid | Line::Fees | Line::Provision => &[],
        Line::OtherOperating
        | Line::OtherNonOperating
        | Line::OtherAfterTax
        | Line::OtherCurrentAssets
        | Line::OtherAssets
        | Line::OtherCurrentLiabilities
        | Line::OtherLiabilities
        | Line::TotalLiabilitiesEquity
        | Line::OtherOperatingCash
        | Line::OtherInvestingCash
        | Line::OtherFinancingCash
        | Line::SharesOutstanding => &[],
    }
}

/// Where a bank's filing puts a shared line under another name.
pub(crate) fn bank_rules(l: Line) -> &'static [Rule] {
    match l {
        // Checked against its parts, so worked out with them.
        Line::Revenue => &[],
        Line::NetIncome => &[Tag(&["NetIncomeLoss", "ProfitLoss"])],
        Line::Cash => &[
            Tag(&["CashAndCashEquivalentsAtCarryingValue"]),
            All(&[&["CashAndDueFromBanks"], &["InterestBearingDepositsInBanks"]]),
            Tag(&["CashCashEquivalentsRestrictedCashAndRestrictedCashEquivalents"]),
        ],
        Line::ShortDebt => &[Tag(&["ShortTermBorrowings"])],
        Line::LongDebt => &[Tag(&[
            "LongTermDebtAndCapitalLeaseObligationsIncludingCurrentMaturities",
            "LongTermDebt",
            "LongTermDebtAndCapitalLeaseObligations",
        ])],
        _ => rules(l),
    }
}

pub(crate) const BANK_REVENUE: Any = &["Revenues", "RevenuesNetOfInterestExpense"];
pub(crate) const BANK_INTEREST_PAID: Any = &["InterestExpenseOperating", "InterestExpense"];
pub(crate) const BANK_PROVISION: Any = &[
    "ProvisionForLoanLeaseAndOtherLosses",
    "FinancingReceivableExcludingAccruedInterestCreditLossExpenseReversal",
    "ProvisionForLoanAndLeaseLosses",
    "ProvisionForLoanLossesExpensed",
];

/// Lines reported as positive payments but shown as cash outflows.
pub(crate) fn is_outflow(l: Line) -> bool {
    matches!(l, Line::Capex | Line::Acquisitions | Line::Dividends | Line::Buybacks)
}

/// Each total, its parts with signs, and which part is the computed remainder.
pub(crate) const SUBTOTALS: &[(Line, &[(Line, i32)], Option<Line>)] = &[
    (
        Line::OperatingIncome,
        &[
            (Line::Revenue, 1),
            (Line::CostOfRevenue, -1),
            (Line::Sga, -1),
            (Line::ResearchDevelopment, -1),
            (Line::OtherOperating, -1),
        ],
        Some(Line::OtherOperating),
    ),
    (
        Line::PretaxIncome,
        &[(Line::OperatingIncome, 1), (Line::InterestExpense, -1), (Line::OtherNonOperating, 1)],
        Some(Line::OtherNonOperating),
    ),
    (
        Line::NetIncomeAll,
        &[(Line::PretaxIncome, 1), (Line::IncomeTax, -1), (Line::OtherAfterTax, 1)],
        Some(Line::OtherAfterTax),
    ),
    (Line::NetIncome, &[(Line::NetIncomeAll, 1), (Line::MinorityIncome, -1)], Some(Line::MinorityIncome)),
    (
        Line::CurrentAssets,
        &[
            (Line::Cash, 1),
            (Line::ShortInvestments, 1),
            (Line::Receivables, 1),
            (Line::Inventory, 1),
            (Line::OtherCurrentAssets, 1),
        ],
        Some(Line::OtherCurrentAssets),
    ),
    (
        Line::TotalAssets,
        &[
            (Line::CurrentAssets, 1),
            (Line::Ppe, 1),
            (Line::LeaseAssets, 1),
            (Line::LongInvestments, 1),
            (Line::Goodwill, 1),
            (Line::Intangibles, 1),
            (Line::Trademarks, 1),
            (Line::OtherAssets, 1),
        ],
        Some(Line::OtherAssets),
    ),
    (
        Line::CurrentLiabilities,
        &[(Line::Payables, 1), (Line::ShortDebt, 1), (Line::OtherCurrentLiabilities, 1)],
        Some(Line::OtherCurrentLiabilities),
    ),
    (
        Line::TotalLiabilities,
        &[(Line::CurrentLiabilities, 1), (Line::LongDebt, 1), (Line::LeaseLiabilities, 1), (Line::OtherLiabilities, 1)],
        Some(Line::OtherLiabilities),
    ),
    (
        Line::TotalLiabilitiesEquity,
        &[
            (Line::TotalLiabilities, 1),
            (Line::TemporaryEquity, 1),
            (Line::ParentEquity, 1),
            (Line::MinorityEquity, 1),
        ],
        None,
    ),
    (
        Line::OperatingCash,
        &[(Line::CfNetIncome, 1), (Line::Depreciation, 1), (Line::StockComp, 1), (Line::OtherOperatingCash, 1)],
        Some(Line::OtherOperatingCash),
    ),
    (
        Line::InvestingCash,
        &[(Line::Capex, 1), (Line::Acquisitions, 1), (Line::OtherInvestingCash, 1)],
        Some(Line::OtherInvestingCash),
    ),
    (
        Line::FinancingCash,
        &[(Line::Dividends, 1), (Line::Buybacks, 1), (Line::OtherFinancingCash, 1)],
        Some(Line::OtherFinancingCash),
    ),
];

/// The same for banks, whose statements lead with interest and have no current items.
pub(crate) const BANK_SUBTOTALS: &[(Line, &[(Line, i32)], Option<Line>)] = &[
    (Line::NetInterestIncome, &[(Line::InterestEarned, 1), (Line::InterestPaid, -1)], None),
    (Line::Revenue, &[(Line::NetInterestIncome, 1), (Line::Fees, 1)], None),
    (Line::PretaxIncome, &[(Line::Revenue, 1), (Line::BankCosts, -1), (Line::Provision, -1)], None),
    SUBTOTALS[2],
    SUBTOTALS[3],
    (
        Line::TotalAssets,
        &[
            (Line::Cash, 1),
            (Line::Securities, 1),
            (Line::Loans, 1),
            (Line::Ppe, 1),
            (Line::Goodwill, 1),
            (Line::Intangibles, 1),
            (Line::OtherAssets, 1),
        ],
        Some(Line::OtherAssets),
    ),
    (
        Line::TotalLiabilities,
        &[(Line::Deposits, 1), (Line::ShortDebt, 1), (Line::LongDebt, 1), (Line::OtherLiabilities, 1)],
        Some(Line::OtherLiabilities),
    ),
    SUBTOTALS[8],
    SUBTOTALS[9],
    SUBTOTALS[10],
    SUBTOTALS[11],
];
