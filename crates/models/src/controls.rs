//! Input policy in engine units. Exceptional reported facts are never clipped.
use tieout_engine::Unit;
pub fn bounds(key: &str, unit: Unit) -> (f64, f64) {
    let stem = key.split('.').next().unwrap_or(key);
    match stem {
        "RiskLink" => (-1., 1.),
        "SellReceivables" | "SellInventory" | "SellFixed" => (0., 100.),
        "TerminalTax" | "MarginalTax" | "TaxRate" | "LossLimit" | "InterestLimit" | "Phase" | "Sweep" | "IntegrationTiming" | "CapexFade" | "ReturnFade"
        | "RiskKeep" | "RiskLeft" | "AdminShare" | "StockShare" | "BetaWeight" | "UsualRecovery" => (0., 1.),
        "MinorityShare" => (0., 0.999999),
        "RiskGrowth" | "RiskMargin" | "RiskRate" | "RiskTerminal" | "ReturnOnNew" | "IntegrationCost" | "DebtRate" | "CapexRate" | "DepreciationRate" => {
            (0., 10.)
        }
        "MinimumCash" | "CashUsed" | "SecuredDebt" | "AwardShares" | "LossesBroughtForward" | "SupplierClaim" | "Debt" => (0., 1e18),
        "Price" | "BasicShares" | "CoverageCovenant" | "NormalizedMultiple" | "DownsideYears" | "FeeYears" => (1e-8, 1e15),
        "DebtGrowth" => (-1., 10.),
        "RepurchasePremium" | "TerminalGrowth" | "OfferPremium" | "TargetIrr" => (-0.999999, 10.),
        "RevolverTurns" | "TermTurns" | "PikTurns" | "NoteTurns" => (0., 100.),
        _ => match unit {
            Unit::Switch => (0., 1.),
            Unit::Days => (0., 3650.),
            Unit::Percent => (-10., 10.),
            Unit::Multiple => (-1e4, 1e4),
            _ => (-1e18, 1e18),
        },
    }
}

pub fn allowed(key: &str, unit: Unit, value: f64) -> bool {
    let (low, high) = bounds(key, unit);
    (low..=high).contains(&value) && (unit != Unit::Switch || value.fract() == 0.)
}
