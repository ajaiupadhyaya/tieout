//! Findings of an independent review, each kept as a test.
mod common;

use tieout_engine::State;
use tieout_models::{CompanyModel, Options, Party};

fn v(m: &CompanyModel, s: &State, key: &str) -> f64 {
    m.model.get(s, m.model.find(key).unwrap_or_else(|| panic!("no {key}")))
}

fn with(m: &CompanyModel, s: &State, edits: &[(&str, f64)]) -> State {
    let mut s = s.clone();
    let edits: Vec<_> = edits.iter().map(|&(k, x)| (m.model.find(k).unwrap_or_else(|| panic!("no {k}")), x)).collect();
    m.model.set(&mut s, &edits);
    s
}

/// Shares for a value of all the equity, by trying a price until it fits.
fn a_share(equity: f64, plain: f64, options: f64, strike: f64) -> f64 {
    let (mut lo, mut hi) = (0.0, 1e6);
    for _ in 0..200 {
        let p: f64 = (lo + hi) / 2.0;
        let count = plain + options * (1.0 - strike / p).max(0.0);
        if p * count > equity { hi = p } else { lo = p }
    }
    lo
}

fn exit_equity(m: &CompanyModel, s: &State) -> (f64, f64, f64) {
    let last = &m.last_actual;
    let unvested = m.model.find(&format!("UnvestedShares.{last}")).map_or(0.0, |c| m.model.get(s, c));
    let own = |k: &str| v(m, s, &format!("{k}.{last}"));
    (v(m, s, "ExitEquityValue"), v(m, s, "BasicShares") + unvested, own("OptionsStrike"))
}

/// Each method has its own value of the equity, so options can be worth something in one and not in the other.
#[test]
fn the_multiple_method_counts_its_own_shares() {
    let m = common::build("KO", 93.59);
    let (equity, plain, strike) = exit_equity(&m, &m.start);
    let options = v(&m, &m.start, &format!("OptionsOutstanding.{}", m.last_actual));
    assert!(v(&m, &m.start, "ValuePerShare") < strike, "worth nothing by the growth method");
    let exit = v(&m, &m.start, "ExitValue");
    assert!(exit > strike);
    assert!(common::close(exit, a_share(equity, plain, options, strike), 1e-9));
    // Below the strike it is the plain count again.
    let low = with(&m, &m.start, &[("ExitShift", -12.0)]);
    let (equity, plain, strike) = exit_equity(&m, &low);
    let exit = v(&m, &low, "ExitValue");
    assert!(exit > 0.0 && exit < strike, "{exit}");
    assert!(common::close(exit, equity / plain, 1e-12));
}

#[test]
fn the_multiple_method_outlives_the_growth_method() {
    for t in ["KO", "JPM"] {
        let m = common::build(t, 90.0);
        let s = with(&m, &m.start, &[("TerminalGrowth", 0.12)]);
        assert!(v(&m, &s, "ValuePerShare").is_nan(), "{t}: growth above the discount rate has no answer");
        assert!(v(&m, &s, "ExitValue") > 0.0, "{t}: the multiple does not depend on it");
    }
}

/// The return on new investment never falls below the cost of capital, wherever that goes.
#[test]
fn the_floor_under_new_returns_follows_the_cost_of_capital() {
    let m = common::build("KO", 90.0);
    let s = with(&m, &m.start, &[("ReturnOnNew", 0.05)]);
    assert!(common::close(v(&m, &s, "ReturnUsed"), v(&m, &s, "Wacc"), 1e-12));
    let dear = with(&m, &s, &[("WaccShift", 0.03)]);
    assert!(common::close(v(&m, &dear, "ReturnUsed"), v(&m, &dear, "Wacc"), 1e-12));
    // Unless someone wants to see growth destroy value.
    let free = with(&m, &s, &[("ReturnFloor", 0.0)]);
    assert_eq!(v(&m, &free, "ReturnUsed"), 0.05);
    assert!(v(&m, &free, "ValuePerShare") < v(&m, &s, "ValuePerShare"));
    // The default is the company's own record, not a guess at the cost of capital.
    for t in common::INDUSTRIAL {
        let m = common::build(t, 100.0);
        assert!(v(&m, &m.start, "ReturnOnNew") <= 0.40, "{t}");
    }
}

/// Suppliers are owed the trade payables. The broader total a quarter gives is another thing.
#[test]
fn payables_keep_one_meaning() {
    let m = common::build("KO", 90.0);
    let filed = &m.rest.as_ref().unwrap().filed;
    assert_eq!(v(&m, &m.start, "Payables.FY25"), 5_649e6);
    assert!(m.model.find(&format!("Payables.{filed}")).is_none(), "the quarter gives only a broader total");
    assert_eq!(v(&m, &m.start, "CarriedPayables"), 5_649e6);
    let owed = v(&m, &m.start, "TradeClaims") - v(&m, &m.start, "CarriedPayables");
    assert!((0.0..2e9).contains(&owed), "leases: {owed}");
    assert!(v(&m, &m.start, "SaleValue") > 0.0, "{}", v(&m, &m.start, "SaleValue"));
}

/// Brands that are never written off do not grow with sales.
#[test]
fn trademarks_are_held_apart_and_flat() {
    let m = common::build("KO", 90.0);
    let filed = &m.rest.as_ref().unwrap().filed;
    assert_eq!(v(&m, &m.start, "Trademarks.FY25"), 12_531e6);
    let now = v(&m, &m.start, &format!("Trademarks.{filed}"));
    assert_eq!(now, 12_459e6);
    for y in &m.forecast_labels {
        assert_eq!(v(&m, &m.start, &format!("Trademarks.{y}")), now, "{y}");
        assert!(v(&m, &m.start, &format!("BalanceCheck.{y}")).abs() < 1.0, "{y}");
    }
    // Where a filing's intangibles already contain them, they are not counted twice.
    for t in ["AAPL", "GOOGL", "PFE"] {
        let m = common::build(t, 100.0);
        assert!(m.model.find(&format!("Trademarks.{}", m.last_actual)).is_none(), "{t}");
    }
}

/// A buyer can spend its cash and what it can sell in a day, above what it needs to run. Not its stakes in bottlers.
#[test]
fn a_merger_draws_on_liquid_funds_alone() {
    let target = Party::from_model(&common::build("PFE", 30.0));
    let m = common::build_with("KO", 90.0, &Options { target: Some(target), ..Default::default() });
    let s = with(&m, &m.start, &[("CashUsed", 1e12), ("StockShare", 0.0)]);
    let at = |k: &str| v(&m, &s, k);
    let liquid = at("BridgeCash") + at("BridgeShort") - at("MinimumCash");
    assert!(common::close(at("CashPaid"), liquid, 1e-12));
    assert!(at("CashPaid") < at("BridgeAssets") - 15e9, "stakes in affiliates stay out");
}

/// Two measures of cash flow, each with its own name, and what lies between them.
#[test]
fn the_two_cash_flows_reconcile() {
    for t in common::INDUSTRIAL {
        let m = common::build(t, 100.0);
        for y in &m.forecast_labels {
            let g = |k: &str| v(&m, &m.start, &format!("{k}.{y}"));
            assert!(common::close(g("AfterCapex"), g("OperatingCash") + g("Capex"), 1e-12), "{t} {y}");
            assert!((g("BridgedFlow") - g("FreeCashFlow")).abs() < 1.0, "{t} {y}: {} and {}", g("BridgedFlow"), g("FreeCashFlow"));
        }
        let names: Vec<_> = ["AfterCapex", "FreeCashFlow", "CashConversion"].iter().map(|k| m.model.find(&format!("{k}.{}", m.forecast_labels[1])).map(|c| m.model.cell(c).label.clone())).collect();
        assert!(names[0] != names[1] && names[2].as_ref().is_some_and(|n| n.contains(names[0].as_ref().unwrap())), "{names:?}");
    }
}

/// A cost the user calls unusual leaves the reported year as it was and no longer weighs on the years ahead.
#[test]
fn unusual_costs_can_be_left_out_of_what_comes_next() {
    let m = common::build("KO", 93.59);
    for y in ["FY23", "FY24", "FY25"] {
        assert_eq!(v(&m, &m.start, &format!("UnusualCosts.{y}")), 0.0);
    }
    assert!(m.model.find("UnusualCosts.FY22").is_none(), "only the years behind the average count");
    // Coca-Cola's FY24: 3,109 million for fairlife, from the note on other operating charges of its annual report.
    let s = with(&m, &m.start, &[("UnusualCosts.FY24", 3109e6)]);
    let gain = 3109e6 / v(&m, &s, "Revenue.FY24") / 3.0;
    for y in &m.forecast_labels {
        let margin = |s: &State| v(&m, s, &format!("OperatingMargin.{y}"));
        let open = if *y == m.forecast_labels[0] { v(&m, &s, "PartMargin.Q4 FY26E") - v(&m, &m.start, "PartMargin.Q4 FY26E") } else { margin(&s) - margin(&m.start) };
        assert!(common::close(open, gain, 1e-9), "{y}: {open} for {gain}");
        assert_eq!(v(&m, &s, &format!("Revenue.{y}")), v(&m, &m.start, &format!("Revenue.{y}")));
    }
    assert_eq!(v(&m, &s, "OperatingIncome.FY24"), v(&m, &m.start, "OperatingIncome.FY24"));
    assert!(v(&m, &s, "ValuePerShare") > v(&m, &m.start, "ValuePerShare"));
}

/// The exact slopes agree with nudging every assumption of a whole model, loops of interest and all.
#[test]
fn slopes_agree_with_nudges_on_whole_models() {
    use tieout_engine::{Kind, Unit};
    for t in ["KO", "DAL", "JPM"] {
        let m = common::build(t, 100.0);
        let out = m.keys.value;
        let slopes = m.model.gradient(&m.start, out);
        let base = m.model.get(&m.start, out);
        let mut checked = 0;
        for (i, c) in m.model.ids().enumerate() {
            let cell = m.model.cell(c);
            let x = m.model.get(&m.start, c);
            if cell.kind != Kind::Input || cell.unit == Unit::Switch || !x.is_finite() {
                continue;
            }
            let h = 1e-6 * x.abs().max(1e-2);
            let side = |by: f64| {
                let mut s = m.start.clone();
                m.model.set(&mut s, &[(c, x + by)]);
                (m.model.get(&s, out) - base) / by
            };
            // Where a limit starts to bite, the two sides differ, and the slope is that of one of them.
            let (up, down) = (side(h), side(-h));
            let near = |a: f64| (a - slopes[i]).abs() * x.abs().max(1e-2) <= 1e-4 * base.abs();
            assert!(near(up) || near(down) || near((up + down) / 2.0), "{t} {}: {} against {up} and {down}", cell.key, slopes[i]);
            checked += usize::from(slopes[i] != 0.0);
        }
        assert!(checked > 30, "{t}: only {checked} assumptions move the value");
    }
}
