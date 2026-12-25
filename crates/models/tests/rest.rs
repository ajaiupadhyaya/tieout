//! The months of the first forecast year that no filing covers yet.
mod common;
use common::*;
use tieout_engine::State;
use tieout_models::{CompanyModel, Rest};

/// Companies whose latest quarterly report the forecast can start from.
const PART_REPORTED: [&str; 13] = ["COST", "DAL", "F", "GOOGL", "HCA", "HD", "KO", "MSFT", "NFLX", "NUE", "PFE", "UNP", "WMT"];

fn at(m: &CompanyModel, s: &State, key: &str, p: &str) -> f64 {
    m.model.get(s, m.model.find(&format!("{key}.{p}")).unwrap_or_else(|| panic!("no {key}.{p}")))
}
fn rest(m: &CompanyModel) -> &Rest {
    m.rest.as_ref().expect("part of the year is reported")
}
fn edited(m: &CompanyModel, edits: &[(tieout_engine::CellId, f64)]) -> State {
    let mut s = m.start.clone();
    m.model.set(&mut s, edits);
    s
}

#[test]
fn the_first_year_is_what_was_reported_and_the_rest() {
    for t in PART_REPORTED {
        let m = build(t, 100.0);
        let r = rest(&m);
        let g = |k: &str, p: &str| at(&m, &m.start, k, p);
        for k in ["Revenue", "OperatingIncome", "NetIncome", "Depreciation"] {
            assert!(close(g(k, &r.filed) + g(k, &r.left), g(k, &r.year), 1e-12), "{t} {k}");
        }
        assert!(close(g("Revenue", &r.last) - g("Revenue", &r.before), g("Revenue", &r.then), 1e-12), "{t}");
    }
    assert!(build("AAPL", 100.0).rest.is_none(), "nothing newer than its annual report");
}

/// The example of the review of 24 December 2026: ten points on the last quarter's growth are ten
/// percent of 11,822, the sales of the same quarter a year earlier.
#[test]
fn ten_points_of_growth_move_only_the_months_left() {
    let m = build("KO", 90.0);
    let r = rest(&m);
    assert_eq!((r.filed.as_str(), r.left.as_str(), r.then.as_str()), ("9M FY26", "Q4 FY26E", "Q4 FY25"));
    assert!(close(at(&m, &m.start, "Revenue", &r.then), 11_822e6, 1e-12));
    let sales = |s: &State| at(&m, s, "Revenue", &r.year);
    let shock = m.model.find(&format!("GrowthShock.{}", r.year)).unwrap();
    for c in [shock, m.keys.growth_shift] {
        assert!(close(sales(&edited(&m, &[(c, 0.10)])) - sales(&m.start), 1_182.2e6, 1e-9));
    }
}

#[test]
fn no_case_and_no_trial_moves_a_reported_dollar() {
    for t in ["KO", "DAL", "MSFT", "JPM", "BAC"] {
        let m = build(t, 100.0);
        let r = rest(&m);
        let profit = if m.is_bank() { "PretaxIncome" } else { "OperatingIncome" };
        let mut states: Vec<State> = m.cases(&m.start).into_iter().map(|c| c.state).collect();
        states.extend((0..20).map(|i| edited(&m, &m.scenario(&m.start, 7, i))));
        for s in &states {
            for k in ["Revenue", profit, "NetIncome"] {
                let filed = at(&m, s, k, &r.year) - at(&m, s, k, &r.left);
                assert!(close(filed, at(&m, &m.start, k, &r.filed), 1e-9), "{t} {k}: {filed}");
            }
        }
    }
}

/// Cash, debt and everything else at the year end follow from the latest balance sheet, not the last annual one.
#[test]
fn balances_open_from_the_latest_report() {
    for t in PART_REPORTED {
        let m = build(t, 100.0);
        let r = rest(&m);
        let g = |k: &str, p: &str| at(&m, &m.start, k, p);
        assert!(close(g("Cash", &r.filed) + g("NetCashChange", &r.left), g("Cash", &r.year), 1e-9), "{t}: cash");
        let debt = |p: &str| ["ShortDebt", "LongDebt"].iter().filter_map(|k| m.model.find(&format!("{k}.{p}"))).map(|c| m.model.get(&m.start, c)).sum::<f64>();
        assert!(close(debt(&r.filed), debt(&r.year), 1e-9), "{t}: debt moves by {} without a reason", debt(&r.year) - debt(&r.filed));
        assert!(g("BalanceCheck", &r.year).abs() < 1.0, "{t}: out by {}", g("BalanceCheck", &r.year));
    }
}

/// What is left of the year's free cash flow is that of the months left, with working capital at the plan's own pace.
#[test]
fn free_cash_flow_still_to_come_reconciles_with_the_months_left() {
    for t in PART_REPORTED {
        let m = build(t, 100.0);
        let r = rest(&m);
        let g = |k: &str, p: &str| at(&m, &m.start, k, p);
        let (oi, tax) = (g("OperatingIncome", &r.left), g("TaxRate", &r.year));
        if g("OperatingIncome", &r.filed) < 0.0 || oi < 0.0 {
            continue;
        }
        let working = g("WorkingChange", &r.year) * g("YearPart", &r.year);
        let by_hand = oi * (1.0 - tax) + g("Depreciation", &r.left) + g("Capex", &r.left) + working;
        assert!(close(by_hand, g("FlowAhead", &r.year), 1e-9), "{t}: {by_hand} against {}", g("FlowAhead", &r.year));
        assert!(close(g("OtherOperatingCash", &r.left) - working, g("WorkingSwing", &r.year), 1e-9), "{t}");
    }
}

/// Without a full balance sheet in the quarterly report there is no opening for the months left.
/// The whole first year is forecast then, and changes to it count for the days still open.
#[test]
fn a_report_without_debt_leaves_the_year_whole() {
    let m = build("CAT", 400.0);
    assert!(m.rest.is_none());
    assert!(m.warnings.iter().any(|w| w.contains("annual balance sheet")), "{:?}", m.warnings);
    let sales = |s: &State| at(&m, s, "Revenue", "FY26E");
    let moved = sales(&edited(&m, &[(m.keys.growth_shift, 0.10)])) - sales(&m.start);
    let open = at(&m, &m.start, "StillOpen", "FY26E");
    assert!(open > 0.2 && open < 0.3, "{open}");
    assert!(close(moved, at(&m, &m.start, "Revenue", "FY25") * 0.10 * open, 1e-9), "{moved}");
}

/// Whatever is worked out for a part of a year has its row on the one screen that shows those parts.
#[test]
fn every_figure_for_part_of_a_year_is_on_its_screen() {
    for t in PART_REPORTED.into_iter().chain(["JPM", "BAC", "GS", "PNC", "SCHW", "USB", "WFC"]) {
        let m = build(t, 100.0);
        let r = rest(&m);
        let on: std::collections::HashSet<_> = m.sheets.iter().find(|s| s.id == tieout_models::SheetId::Stub).unwrap().rows.iter().flat_map(|r| r.cells.iter().flatten().copied()).collect();
        let off: Vec<&str> = m.model.ids().filter(|c| !on.contains(c)).map(|c| m.model.cell(c)).filter(|c| c.period.as_deref().is_some_and(|p| p == r.left || p == r.then)).map(|c| c.key.as_str()).collect();
        assert!(off.is_empty(), "{t}: {off:?}");
    }
}
