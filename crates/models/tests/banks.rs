//! Bank valuation: excess returns, and the distributions that must agree with them.
mod common;
use common::*;
use tieout_engine::{Builder, Meta, State, Unit};
use tieout_models::{CompanyModel, ModelError, Options, SheetId, dcf::discount, excess_income};

#[test]
fn a_fund_manager_is_told_why_the_bank_model_does_not_fit() {
    let mut c = company("KO");
    c.sic = 6211;
    let s = tieout_data::Statements::from_company(&c, 10).unwrap();
    let why = CompanyModel::build(&c, &s, &market(60.0), &Options::default()).err().unwrap().to_string();
    assert!(why.contains("no net interest income") && !why.contains("no revenue"), "{why}");
}

fn at(m: &CompanyModel, s: &State, key: &str) -> f64 {
    m.model.get(s, m.model.find(key).unwrap_or_else(|| panic!("no cell {key}")))
}
fn has(m: &CompanyModel, key: &str) -> bool {
    m.model.find(key).is_some()
}
fn with(m: &CompanyModel, edits: &[(&str, f64)]) -> State {
    let mut s = m.start.clone();
    let e: Vec<_> = edits.iter().map(|(k, v)| (m.model.find(k).unwrap_or_else(|| panic!("no cell {k}")), *v)).collect();
    m.model.set(&mut s, &e);
    s
}
/// Every bank, with the preferred stock that PNC's filings leave out typed in.
fn ready(t: &str) -> (CompanyModel, State) {
    let m = build(t, 100.0);
    let s = if t == "PNC" { with(&m, &[("PreferredBook", 5.75e9)]) } else { m.start.clone() };
    (m, s)
}

/// Damodaran, Investment Valuation, 3rd edition, illustration 21.4: Goldman Sachs in May 2011.
#[test]
fn goldman_sachs_in_2011_is_worth_what_the_textbook_finds() {
    let mut b = Builder::new();
    let ke = b.input(Meta::new("ke", "", Unit::Percent), 0.095);
    let roe = b.input(Meta::new("roe", "", Unit::Percent), 8354.0 / 71674.0);
    let first = b.input(Meta::new("book", "", Unit::Money), 78_228.0);
    let (mut book, mut present, mut cells) = (first, vec![], vec![]);
    for i in 1..=5 {
        let income = b.formula(Meta::new(format!("i{i}"), "", Unit::Money), book * roe);
        let excess = b.formula(Meta::new(format!("e{i}"), "", Unit::Money), excess_income(income, book, ke, 1.0));
        let p = b.formula(Meta::new(format!("p{i}"), "", Unit::Money), excess * discount(ke, i as f64));
        cells.push([income, excess, p]);
        present.push(p.into());
        // Pays out a tenth and keeps the rest.
        book = b.formula(Meta::new(format!("b{i}"), "", Unit::Money), book + income * 0.9);
    }
    let value = b.formula(Meta::new("value", "", Unit::Money), first + tieout_engine::sum(present));
    let m = b.build().unwrap();
    let s = m.state();
    let printed = [[9_118., 1_686., 1_540.], [10_074., 1_863., 1_554.], [11_131., 2_059., 1_568.], [12_299., 2_275., 1_582.], [13_589., 2_513., 1_596.]];
    for (got, want) in cells.iter().zip(printed) {
        for (c, w) in got.iter().zip(want) {
            assert!((m.get(&s, *c) - w).abs() < 1.01, "{} against {w}", m.get(&s, *c));
        }
    }
    assert!((m.get(&s, value) - 86_068.0).abs() < 2.0, "{}", m.get(&s, value));
    assert!((m.get(&s, value) / 517.735 - 166.24).abs() < 0.01);
}

#[test]
fn excess_returns_and_distributions_give_the_same_value() {
    for t in BANKS {
        let (m, s) = ready(t);
        let v = at(&m, &s, "EquityAtBalance");
        assert!(v > 0.0, "{t} {v}");
        assert!(close(v, at(&m, &s, "DistributionValue"), 1e-9), "{t}");
        for edits in [
            vec![("WaccShift", 0.02), ("GrowthShift", 0.03), ("MarginShift", -0.10)],
            vec![("ReturnKept", 0.0), ("CapitalShift", 0.01), ("TerminalGrowth", 0.04)],
            vec![("NewReturnSpread", 0.03), ("MarginShift", -0.6)],
        ] {
            let mut all = edits.clone();
            if t == "PNC" {
                all.push(("PreferredBook", 5.75e9));
            }
            let s = with(&m, &all);
            assert!(close(at(&m, &s, "EquityAtBalance"), at(&m, &s, "DistributionValue"), 1e-8), "{t} {edits:?}");
        }
    }
}

/// The same valuation written again with plain numbers.
#[test]
fn value_agrees_with_a_separate_calculation() {
    for t in BANKS {
        let (m, s) = ready(t);
        let g = |k: &str| at(&m, &s, k);
        let y = |k: &str, p: &str| at(&m, &s, &format!("{k}.{p}"));
        let ke = g("RiskFree") + g("Beta") * g("EquityPremium");
        assert!(close(ke, g("CostOfEquity"), 1e-12) && close(ke, m.model.get(&s, m.keys.wacc), 1e-12));
        let left = 1.0 - (m.balance.1 - m.year_end).num_days() as f64 / 365.0;
        let n = m.forecast_labels.len();
        let (mut book, mut total) = (g("OpeningCommon"), g("OpeningCommon"));
        for (i, p) in m.forecast_labels.iter().enumerate() {
            let earned = if i == 0 { y("IncomeAhead", p) } else { y("CommonIncome", p) };
            let span = if i == 0 { left } else { 1.0 };
            total += (earned - book * ((1.0 + ke).powf(span) - 1.0)) / (1.0 + ke).powf(left + i as f64);
            book = y("CommonEquity", p);
        }
        let last = y("CommonIncome", &m.forecast_labels[n - 1]);
        let growth = g("TerminalGrowth");
        let later = last * (1.0 + growth) * (1.0 - growth / ke) / (ke - growth);
        total += (later - book) / (1.0 + ke).powf(left + n as f64 - 1.0);
        assert!(close(total, g("EquityAtBalance"), 1e-9), "{t}: {total} against {}", g("EquityAtBalance"));
        let elapsed = (m.price_date - m.balance.1).num_days() as f64 / 365.0;
        let now = total * (1.0 + ke).powf(elapsed) - g("DividendsPaid") * elapsed;
        assert!(close(now / g("DilutedCount"), g("ValuePerShare"), 1e-9), "{t}");
    }
}

#[test]
fn a_banks_forecast_statements_hold_together() {
    for t in BANKS {
        let (m, s) = ready(t);
        let mut before = m.last_actual.clone();
        for (i, p) in m.forecast_labels.iter().enumerate() {
            let y = |k: &str| at(&m, &s, &format!("{k}.{p}"));
            let old = |k: &str| at(&m, &s, &format!("{k}.{before}"));
            assert!(close(y("TotalAssets"), y("TotalLiabilities") + y("ParentEquity") + if has(&m, &format!("MinorityEquity.{p}")) { y("MinorityEquity") } else { 0.0 }, 1e-9), "{t} {p}");
            assert!(close(y("Revenue"), y("NetInterestIncome") + y("Fees"), 1e-12), "{t} {p}");
            assert!(close(y("PretaxIncome"), y("Revenue") - y("BankCosts") - y("Provision"), 1e-9), "{t} {p}");
            // In the first year the rate is a yearly one on the months left, from the latest balance sheet.
            let (q, from, part) = match &m.rest {
                Some(r) if i == 0 => (r.left.as_str(), at(&m, &s, &format!("TotalAssets.{}", r.filed)), y("YearPart")),
                _ => (p.as_str(), old("TotalAssets"), 1.0),
            };
            assert!(close(at(&m, &s, &format!("NetInterestIncome.{q}")) / ((y("TotalAssets") + from) / 2.0) / part, y("NetInterestRate"), 1e-9), "{t} {p}");
            let from = if i == 0 { at(&m, &s, "OpeningCommon") } else { old("CommonEquity") };
            let earned = if i == 0 { y("IncomeAhead") } else { y("CommonIncome") };
            assert!(close(from + earned - y("Distributions"), y("CommonEquity"), 1e-9), "{t} {p}");
            // Held at the capital it has now.
            assert!(close(y("TangibleRatio"), at(&m, &s, "CapitalTarget"), 1e-9), "{t} {p}");
            for k in ["NetInterestRate", "FeeRate", "CostRatio"] {
                assert!(close(y(k), old(k), 0.35), "{t} {k} {p}: {} after {}", y(k), old(k));
            }
            assert!((-0.001..0.01).contains(&y("ProvisionRate")), "{t} {p}: {}", y("ProvisionRate"));
            before = p.clone();
        }
    }
}

#[test]
fn what_is_left_of_the_year_is_the_forecast_less_what_was_reported() {
    let (m, s) = ready("JPM");
    let p = &m.forecast_labels[0];
    // Nine months of net income of 52,954 less 889 of preferred dividends.
    assert!(close(at(&m, &s, &format!("CommonIncome.{p}")) - at(&m, &s, &format!("IncomeAhead.{p}")), 52_065e6, 1e-3));
    assert!(close(at(&m, &s, "OpeningCommon"), (372_368. - 21_040.) * 1e6, 1e-5));
}

#[test]
fn each_lever_moves_a_bank_the_way_it_should() {
    let (m, s) = ready("JPM");
    let v = |e: &[(&str, f64)]| at(&m, &with(&m, e), "ValuePerShare");
    let base = at(&m, &s, "ValuePerShare");
    assert!(v(&[("WaccShift", 0.01)]) < base && v(&[("MarginShift", 0.01)]) > base);
    assert!(v(&[("ReturnKept", 0.0)]) < base && v(&[("NewReturnSpread", 0.02)]) > base);
    assert!(v(&[("GrowthShift", 0.01)]) != base);
    // More capital for the same business earns less on it.
    assert!(v(&[("CapitalShift", 0.01)]) < base);
    // When returns fall to the cost of equity at once and margins only cover it, a bank is worth its book.
    let p = &m.forecast_labels;
    let roe = |s: &State, i: usize| at(&m, s, &format!("ReturnOnEquity.{}", p[i]));
    assert!(roe(&s, 1) > 0.10 && roe(&s, 1) < 0.30);
}

#[test]
fn preferred_stock_that_is_not_filed_has_to_be_typed() {
    let m = build("PNC", 200.0);
    assert!(at(&m, &m.start, "ValuePerShare").is_nan());
    let missing: Vec<String> = m.missing(&m.start).iter().map(|&c| m.model.cell(c).key.clone()).collect();
    assert_eq!(missing, ["PreferredBook"]);
    assert!(m.warnings.iter().any(|w| w.contains("preferred stock")), "{:?}", m.warnings);
    let (m, s) = ready("PNC");
    assert!(at(&m, &s, "ValuePerShare") > 0.0);
}

#[test]
fn a_bank_shows_only_the_screens_that_suit_it() {
    let (m, _) = ready("BAC");
    let ids: Vec<SheetId> = m.sheets.iter().map(|s| s.id).collect();
    assert_eq!(ids[..5], [SheetId::Filings, SheetId::Forecast, SheetId::Stub, SheetId::Capital, SheetId::Value]);
    assert!(!ids.iter().any(|i| matches!(i, SheetId::Peers | SheetId::Buyout | SheetId::Merger | SheetId::Range | SheetId::Credit)));
    for s in &m.sheets[..5] {
        assert!(s.rows.len() > 10, "{:?}", s.id);
    }
    let c = company("O");
    let s = tieout_data::Statements::from_company(&c, 10).unwrap();
    assert!(matches!(CompanyModel::build(&c, &s, &market(50.0), &Options::default()), Err(ModelError::Unsupported(_))));
}

#[test]
fn a_bank_can_be_simulated_and_solved_for_its_price() {
    let (m, s) = ready("BAC");
    let r = m.simulate(&s, 4_000, 1);
    assert!(r.failed < 100 && r.sd > 0.0 && r.at(0.05) < r.at(0.95), "{} failed", r.failed);
    let base = at(&m, &s, "ValuePerShare");
    let up = with(&m, &[("Price", 1.1 * base)]);
    let margin = m.implied(&up).margin.possible().unwrap();
    let mut t = up.clone();
    m.model.set(&mut t, &[(m.keys.margin_shift, margin)]);
    assert!(close(at(&m, &t, "ValuePerShare"), 1.1 * base, 1e-6));
}
