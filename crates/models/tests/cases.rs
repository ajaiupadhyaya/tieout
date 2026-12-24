//! The four cases every company opens with, and what they are compared by.
mod common;

use common::{build, build_with, close};
use tieout_models::{Case, CompanyModel, Options, Party};

fn of(m: &CompanyModel, c: &Case, key: &str) -> f64 {
    m.model.get(&c.state, m.model.find(key).unwrap_or_else(|| panic!("no {key}")))
}

#[test]
fn every_company_opens_with_four_cases_in_order_of_value() {
    for t in common::INDUSTRIAL.into_iter().chain(common::BANKS) {
        let m = build(t, 90.0);
        let cases = m.cases(&m.start);
        assert_eq!(cases.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Base", "Upside", "Downside", "Stress"], "{t}");
        let [base, up, down, hard] = [0, 1, 2, 3].map(|i| m.model.get(&cases[i].state, m.keys.value));
        if base.is_nan() {
            continue; // a figure no source gives
        }
        assert_eq!(base, m.model.get(&m.start, m.keys.value), "{t}");
        assert!(down < base && base < up, "{t}: {down} {base} {up}");
        assert!(hard < down, "{t}: stress {hard}, downside {down}");
    }
}

#[test]
fn a_case_keeps_only_what_it_changes_and_says_where_that_comes_from() {
    let m = build("KO", 90.0);
    let cases = m.cases(&m.start);
    assert!(cases[0].own.is_empty());
    for c in &cases[1..] {
        let differs: Vec<_> = m.model.ids().filter(|&x| m.model.cell(x).kind == tieout_engine::Kind::Input && m.model.get(&c.state, x).to_bits() != m.model.get(&m.start, x).to_bits()).collect();
        assert!(!differs.is_empty() && differs.iter().all(|x| c.own.contains_key(x)), "{}", c.name);
    }
    assert!(cases[1].about.contains("one standard deviation") && cases[1].about.contains("from the 10 years to FY25"), "{}", cases[1].about);
    assert!(cases[3].about.contains("worst"), "{}", cases[3].about);
}

#[test]
fn stress_is_the_downside_with_the_worst_year_of_the_past_ten_on_top() {
    for t in ["KO", "DAL", "JPM", "MSFT", "COST"] {
        let m = build(t, 90.0);
        let cases = m.cases(&m.start);
        let (down, hard) = (&cases[2], &cases[3]);
        let sales = if t == "JPM" { "TotalAssets" } else { "Revenue" };
        let part: Vec<f64> = m.forecast_labels.iter().map(|y| of(&m, hard, &format!("{sales}.{y}")) / of(&m, down, &format!("{sales}.{y}"))).collect();
        let first = part.iter().position(|x| (x - 1.0).abs() > 1e-9).unwrap();
        // Three months into a year only the rest of it can still fall.
        let open = m.rest.as_ref().filter(|_| first == 0).map_or(1.0, |r| of(&m, down, &format!("Revenue.{}", r.left)) / of(&m, down, &format!("Revenue.{}", r.year)));
        let fall = (1.0 - part[first]) / open;
        assert!((0.0999..0.3001).contains(&fall), "{t}: {fall}");
        // It comes back in a straight line over three years.
        for (i, x) in part.iter().enumerate().skip(first) {
            let left = (1.0 - (i - first) as f64 / 3.0).max(0.0);
            assert!(close(*x, 1.0 - fall * left * if i == first { open } else { 1.0 }, 1e-9), "{t}: {part:?}");
        }
        if t != "JPM" {
            // The same downturn the credit screen puts the company through.
            assert!(close(fall, of(&m, hard, "DownsideRevenue"), 1e-9));
            let squeeze = of(&m, down, &format!("OperatingMargin.{}", m.forecast_labels[first])) - of(&m, hard, &format!("OperatingMargin.{}", m.forecast_labels[first]));
            assert!(squeeze > 0.8 * open * of(&m, hard, "DownsideMargin"), "{t}: {squeeze}");
        }
    }
}

#[test]
fn earnings_per_share_are_forecast_for_every_company() {
    let target = Party::from_model(&build("NUE", 80.0));
    let m = build_with("KO", 90.0, &Options { target: Some(target), ..Default::default() });
    for y in &m.forecast_labels {
        let g = |k: &str| m.model.get(&m.start, m.model.find(k).unwrap());
        assert!(close(g(&format!("EarningsPerShare.{y}")), g(&format!("NetIncome.{y}")) / g("SharesNow"), 1e-14));
        if m.model.find(&format!("OwnEps.{y}")).is_some() {
            assert_eq!(g(&format!("EarningsPerShare.{y}")), g(&format!("OwnEps.{y}")));
        }
    }
    let m = build("JPM", 300.0);
    let g = |k: &str| m.model.get(&m.start, m.model.find(k).unwrap());
    let y = &m.forecast_labels[2];
    assert!(close(g(&format!("EarningsPerShare.{y}")), g(&format!("CommonIncome.{y}")) / g("SharesNow"), 1e-14));
}

#[test]
fn cases_are_compared_by_value_return_leverage_and_earnings_per_share() {
    let target = Party::from_model(&build("NUE", 80.0));
    let m = build_with("KO", 90.0, &Options { target: Some(target), ..Default::default() });
    let last = m.forecast_labels.last().unwrap();
    let keys: Vec<String> = m.compared().into_iter().map(|c| m.model.cell(c).key.clone()).collect();
    for k in ["ValuePerShare", "Upside", "SponsorIrr", "SponsorMultiple"].map(String::from).into_iter().chain([format!("Leverage.{last}"), format!("EarningsPerShare.{last}")]) {
        assert!(keys.contains(&k), "{k} is not in {keys:?}");
    }
    assert!(keys.iter().any(|k| k.starts_with("DebtLeverage.")) && keys.iter().any(|k| k.starts_with("Accretion.")));
    // A downturn that has faded by the last year still shows in the year it comes.
    let cases = m.cases(&m.start);
    let hit = format!("Leverage.{}", m.forecast_labels[1]);
    assert!(keys.contains(&hit) && of(&m, &cases[3], &hit) > of(&m, &cases[2], &hit));
    let m = build("JPM", 300.0);
    let keys: Vec<String> = m.compared().into_iter().map(|c| m.model.cell(c).key.clone()).collect();
    assert!(keys[0] == "ValuePerShare" && keys.iter().any(|k| k.starts_with("ReturnOnEquity.")), "{keys:?}");
}

#[test]
fn a_table_across_two_assumptions_is_a_full_recalculation_each_time() {
    let m = build("DAL", 60.0);
    let find = |k: &str| m.model.find(k).unwrap();
    let (premium, exit) = (find("OfferPremium"), find("ExitShift"));
    let of = [find("SponsorIrr"), find("SponsorMultiple")];
    let out = m.across(&m.start, (premium, &[-0.1, 0.0]), (exit, &[0.0, 1.0]), &of);
    assert_eq!(out.len(), 2);
    for (k, &c) in of.iter().enumerate() {
        assert_eq!(out[k][1][0], m.model.get(&m.start, c));
        let mut s = m.start.clone();
        m.model.set(&mut s, &[(premium, m.model.get(&m.start, premium) - 0.1), (exit, m.model.get(&m.start, exit) + 1.0)]);
        assert!(close(out[k][0][1], m.model.get(&s, c), 1e-12));
    }
    assert!(out[0][0][0] > out[0][1][0] && out[0][1][1] > out[0][1][0], "cheaper to buy and dearer to sell both help");
}
