//! What each assumption may be. The app, the workbook and the checks all read these.

use tieout_engine::{Cell, Unit};

/// The lowest and highest figure that makes sense for an assumption, in the units of the model.
/// They are wide: inside them a figure can still be a poor guess, outside them it is a slip.
pub fn limits(cell: &Cell) -> (f64, f64) {
    let key = cell.key.split('.').next().unwrap_or_default();
    match (key, cell.unit) {
        ("GrowthShift" | "GrowthShock" | "MarginShift" | "MarginShock", _) => (-1.0, 1.0),
        ("WaccShift" | "CapitalShift", _) => (-0.2, 0.2),
        ("TerminalGrowth", _) => (-0.05, 0.1),
        ("GrowthRate", _) => (-0.9, 3.0),
        ("OfferPremium" | "DealPremium", _) => (-0.5, 3.0),
        ("NewReturnSpread" | "MinorityShare", _) => (-0.5, 0.95),
        ("OtherOperatingRate", _) => (-1.0, 3.0),
        ("CostOfRevenueRate" | "SgaRate" | "ResearchDevelopmentRate" | "CapexRate" | "CostRatio" | "PayoutRate", _) => (0.0, 3.0),
        ("ProvisionRate", _) => (-0.1, 0.5),
        ("BuybackRate" | "TargetShift", _) => (if key == "TargetShift" { -5.0 } else { 0.0 }, 5.0),
        ("ReturnOnNew" | "ProjectReturn" | "TargetIrr" | "ShareVolatility", _) => (0.0, 2.0),
        ("CovenantCushion" | "IntegrationCost" | "ExpandShare" | "ExpandPrice", _) => (0.0, 5.0),
        ("RiskLink", _) => (-1.0, 1.0),
        ("ExitShift", _) => (-100.0, 100.0),
        ("FeeYears" | "WriteUpLife", _) => (1.0, 50.0),
        ("OptionYears" | "DownsideYears", _) => (0.1, 50.0),
        ("RegressionBeta" | "UnleveredBeta" | "IndustryBeta" | "OtherBeta", _) => (-1.0, 5.0),
        ("MinimumCash" | "SecuredDebt" | "CashUsed" | "AmortizationYearly" | "PreferredYearly" | "DividendsPaid" | "OtherDebt" | "Debt" | "Preferred" | "PreferredBook", _) => (0.0, 1e15),
        (_, Unit::Percent | Unit::Switch) => (0.0, 1.0),
        (_, Unit::Multiple) => (0.0, 200.0),
        (_, Unit::Days) => (0.0, 2000.0),
        (_, Unit::Shares | Unit::PerShare) => (0.0, 1e15),
        (_, Unit::Money | Unit::Number | Unit::Date) => (-1e15, 1e15),
    }
}
