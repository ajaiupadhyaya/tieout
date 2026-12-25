//! What the model can say about itself: whether it adds up, what the filings prove, and whether it could happen.
mod common;
use common::*;
use tieout_engine::{Kind, State, Unit};
use tieout_models::{Answer, Area, CompanyModel, Found, Options, Outcome, Party, limits};

fn v(m: &CompanyModel, s: &State, key: &str) -> f64 {
    m.model.get(s, m.model.find(key).unwrap_or_else(|| panic!("no {key}")))
}
fn with(m: &CompanyModel, s: &State, edits: &[(&str, f64)]) -> State {
    let mut s = s.clone();
    let edits: Vec<_> = edits.iter().map(|&(k, x)| (m.model.find(k).unwrap_or_else(|| panic!("no {k}")), x)).collect();
    m.model.set(&mut s, &edits);
    s
}
fn check(m: &CompanyModel, s: &State, words: &str) -> Found {
    let all = m.checks();
    let c = all.iter().find(|c| c.label.contains(words)).unwrap_or_else(|| panic!("no check says {words}: {:?}", all.iter().map(|c| &c.label).collect::<Vec<_>>()));
    m.look_at(s, c)
}

#[test]
fn a_model_as_it_opens_adds_up() {
    for t in INDUSTRIAL.iter().chain(&BANKS).filter(|t| !["F", "PNC"].contains(t)) {
        let m = build(t, 100.0);
        for c in m.checks().iter().filter(|c| c.area == Area::Arithmetic) {
            assert_eq!(m.look_at(&m.start, c).outcome, Outcome::Pass, "{t}: {}", c.label);
        }
    }
}

/// A stress case can be worked out correctly and still break what lenders ask for.
#[test]
fn a_broken_covenant_is_a_question_and_not_an_error() {
    let m = build("KO", 93.59);
    let stress = &m.cases(&m.start).into_iter().find(|c| c.name == "Stress").unwrap().state;
    let found = check(&m, stress, "leverage covenant");
    assert_eq!(found.outcome, Outcome::Look);
    let years: Vec<&String> = m.sheets.iter().find(|s| s.id == tieout_models::SheetId::Buyout).unwrap().columns.iter().skip(1).collect();
    let rooms: Vec<f64> = years.iter().map(|y| v(&m, stress, &format!("LeverageRoom.{y}"))).collect();
    assert_eq!(found.first.as_ref(), years.iter().zip(&rooms).find(|x| *x.1 < 0.0).map(|x| *x.0));
    let worst = rooms.iter().copied().fold(f64::INFINITY, f64::min);
    assert_eq!(found.worst, worst);
    assert_eq!(v(&m, stress, "LeverageWorst"), worst, "beside the return");
    for c in m.checks().iter().filter(|c| c.area == Area::Arithmetic) {
        assert_eq!(m.look_at(stress, c).outcome, Outcome::Pass, "{}", c.label);
    }
}

#[test]
fn a_revolver_never_lends_more_than_its_size() {
    let m = build("DAL", 60.0);
    let s = with(&m, &m.start, &[("GrowthRate.FY27E", -0.6), ("RevolverTurns", 0.2)]);
    let years = m.sheets.iter().find(|s| s.id == tieout_models::SheetId::Buyout).unwrap().columns.clone();
    let mut short = 0.0f64;
    for y in &years[1..] {
        let g = |k: &str| v(&m, &s, &format!("{k}.{y}"));
        assert!(g("BuyoutRevolver") <= v(&m, &s, "RevolverLimit") + 1.0, "{y}");
        assert!(g("BuyoutCheck").abs() < 1.0, "{y}: the balance sheet still balances");
        assert!((g("BuyoutCash") - (v(&m, &s, "MinimumCash") - g("FundingGap"))).abs() < 1.0 || g("FundingGap") == 0.0, "{y}");
        short = short.max(g("FundingGap"));
    }
    assert!(short > 0.0);
    assert_eq!(v(&m, &s, "MoneyShort"), short);
    assert_eq!(check(&m, &s, "revolver").outcome, Outcome::Look);
    assert_eq!(v(&m, &m.start, "MoneyShort"), 0.0);
}

/// Every figure the app opens with, in every case, is one a person could have typed.
#[test]
fn defaults_are_within_their_own_limits() {
    for t in INDUSTRIAL.iter().chain(&BANKS) {
        let o = Options { target: Some(Party::from_model(&build("KO", 90.0))).filter(|_| *t == "HD"), ..Default::default() };
        let m = build_with(t, 100.0, &o);
        for case in m.cases(&m.start) {
            for c in m.model.ids().filter(|&c| m.model.cell(c).kind == Kind::Input) {
                let (x, (lo, hi)) = (m.model.get(&case.state, c), limits(m.model.cell(c)));
                assert!(lo < hi && (x.is_nan() || (lo..=hi).contains(&x)), "{t} {} {}: {x} outside {lo} to {hi}", case.name, m.model.cell(c).key);
            }
        }
    }
    let m = build("KO", 90.0);
    let tax = limits(m.model.cell(m.model.find("TerminalTax").unwrap()));
    assert_eq!(tax, (0.0, 1.0));
}

#[test]
fn a_tax_rate_above_all_the_profit_is_questioned() {
    let m = build("KO", 90.0);
    let words = "assumption is within";
    assert_eq!(check(&m, &m.start, words).outcome, Outcome::Pass);
    let found = check(&m, &with(&m, &m.start, &[("TerminalTax", 1.2)]), words);
    assert_eq!(found.outcome, Outcome::Look);
    assert_eq!(found.first.as_deref(), Some("Tax rate after the forecast"));
}

#[test]
fn a_price_out_of_reach_is_not_explained_by_impossible_costs() {
    let m = build("KO", 90.0);
    let i = m.implied(&m.start);
    let Answer::At(x) = i.margin else { panic!("{:?}", i.margin) };
    let s = with(&m, &m.start, &[("MarginShift", x)]);
    assert!(close(v(&m, &s, "ValuePerShare"), 90.0, 1e-6));
    // At ten times the price the margin asked for is more than there is after the cost of goods.
    let m = build("KO", 400.0);
    assert!(matches!(m.implied(&m.start).margin, Answer::Outside(_) | Answer::None), "{:?}", m.implied(&m.start).margin);
    let y = &m.forecast_labels[1];
    let s = with(&m, &m.start, &[("MarginShift", 0.9)]);
    assert!(v(&m, &s, &format!("OtherCosts.{y}")) < 0.0);
    assert_eq!(check(&m, &s, "costs").outcome, Outcome::Look);
}

#[test]
fn sales_below_nothing_are_questioned() {
    let m = build("KO", 90.0);
    let s = with(&m, &m.start, &[("GrowthShift", -1.2)]);
    assert_eq!(check(&m, &s, "Sales").outcome, Outcome::Look);
}

#[test]
fn what_a_filing_cannot_prove_is_not_passed() {
    let m = build("KO", 90.0);
    let all = m.checks();
    let filings: Vec<_> = all.iter().filter(|c| c.area == Area::Filings).map(|c| (c.label.clone(), m.look_at(&m.start, c))).collect();
    let sheet = filings.iter().find(|f| f.0.contains("Assets = ")).unwrap();
    assert_eq!(sheet.1.outcome, Outcome::Untested, "no total of liabilities is filed: {filings:?}");
    assert!(!sheet.1.words.is_empty());
    assert!(filings.iter().any(|f| f.1.outcome == Outcome::Pass));
}

#[test]
fn a_multiple_says_how_many_companies_are_behind_it() {
    let peers: Vec<Party> = ["HD", "DAL", "XOM"].iter().map(|t| Party::from_model(&build(t, 100.0))).collect();
    let mut peers = peers;
    peers[1].ltm.ebitda = Some(-1e9);
    peers[1].so_far = None;
    let m = build_with("KO", 90.0, &Options { peers, ..Default::default() });
    let found = check(&m, &m.start, "EV ÷ EBITDA, LTM");
    assert_eq!((found.outcome, found.words.as_str()), (Outcome::Look, "2 of 3, without DAL"));
    let r = m.ranges(&m.start).into_iter().find(|r| r.label.contains("EBITDA of peers, LTM")).unwrap();
    assert!(r.note.contains("2 of 3"), "{}", r.note);
}

#[test]
fn a_switch_takes_one_or_zero() {
    let m = build("KO", 90.0);
    for c in m.model.ids().filter(|&c| m.model.cell(c).unit == Unit::Switch && m.model.cell(c).kind == Kind::Input) {
        assert_eq!(limits(m.model.cell(c)), (0.0, 1.0));
    }
}

/// Next to its answer in the workbook a check has room for some 58 letters. Excel cuts off the rest.
#[test]
fn every_check_fits_its_column() {
    let options = Options { target: Some(Party::from_model(&build("NUE", 80.0))), ..Default::default() };
    for m in [build("JPM", 100.0), build_with("DAL", 100.0, &options)] {
        for c in m.checks() {
            assert!(c.label.chars().count() <= 58, "{}", c.label);
        }
    }
}
