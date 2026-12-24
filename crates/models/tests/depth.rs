mod common;
use common::*;
use tieout_engine::State;
use tieout_models::{CompanyModel, normal, spread_of};

fn v(m: &CompanyModel, s: &State, key: &str) -> f64 {
    m.model.get(s, m.model.find(key).unwrap_or_else(|| panic!("no cell {key}")))
}
fn at(m: &CompanyModel, key: &str) -> f64 {
    v(m, &m.start, key)
}
fn with(m: &CompanyModel, edits: &[(&str, f64)]) -> State {
    let mut s = m.start.clone();
    let edits: Vec<_> = edits.iter().map(|(k, v)| (m.model.find(k).unwrap_or_else(|| panic!("no cell {k}")), *v)).collect();
    m.model.set(&mut s, &edits);
    s
}
const STILL: [(&str, f64); 4] = [("RiskGrowth", 0.0), ("RiskMargin", 0.0), ("RiskRate", 0.0), ("RiskTerminal", 0.0)];

// --- Simulation ------------------------------------------------------------------------

#[test]
fn the_normal_quantile_matches_published_values() {
    // Standard normal table, and Wichura (1988) AS 241 test values for the tails.
    for (p, z) in [(0.5, 0.0), (0.975, 1.959963984540054), (0.95, 1.6448536269514722), (0.25, -0.6744897501960817), (0.001, -3.090232306167813), (1e-20, -9.262340089798408)] {
        assert!((normal(p) - z).abs() < 1e-12 * z.abs().max(1.0), "{p}: {} against {z}", normal(p));
    }
}

#[test]
fn a_simulation_without_uncertainty_repeats_the_model() {
    for t in ["KO", "NUE", "NFLX"] {
        let m = build(t, 60.0);
        let s = with(&m, &STILL);
        let r = m.simulate(&s, 100, 1);
        assert_eq!((r.trials, r.failed, r.values.len()), (100, 0, 100));
        assert!(r.values.iter().all(|x| *x == at(&m, "ValuePerShare")), "{t}");
        assert_eq!(r.sd, 0.0);
    }
}

#[test]
fn a_simulation_is_the_model_run_again_and_again() {
    let m = build("KO", 60.0);
    let r = m.simulate(&m.start, 300, 7);
    let mut found = vec![];
    for t in 0..300 {
        let mut s = m.start.clone();
        m.model.set(&mut s, &m.scenario(&m.start, 7, t));
        found.push(v(&m, &s, "ValuePerShare"));
        assert_eq!(v(&m, &s, "BalanceCheck.FY28E"), v(&m, &s, "BalanceCheck.FY28E"));
        assert!(v(&m, &s, "BalanceCheck.FY28E").abs() < 1.0, "the balance sheet holds in every trial");
    }
    found.retain(|x| !x.is_nan());
    found.iter_mut().for_each(|x| *x = x.max(0.0));
    found.sort_by(f64::total_cmp);
    assert_eq!(found, r.values);
}

#[test]
fn draws_have_the_spread_persistence_and_correlation_asked_for() {
    let m = build("KO", 60.0);
    let s = with(&m, &[("RiskGrowth", 0.04), ("RiskMargin", 0.02), ("RiskKeep", 0.6), ("RiskLink", 0.5), ("RiskRate", 0.01), ("RiskTerminal", 0.002)]);
    let n = 40_000;
    let get = |t: usize| {
        let e = m.scenario(&s, 3, t);
        let of = |k: &str| e.iter().find(|x| x.0 == m.model.find(k).unwrap()).unwrap().1;
        [of("GrowthShock.FY26E"), of("GrowthShock.FY27E"), of("MarginShock.FY26E"), of("MarginShock.FY27E"), of("MarginShock.FY30E"), of("WaccShift"), of("TerminalGrowth")]
    };
    let rows: Vec<_> = (0..n).map(get).collect();
    let mean = |i: usize| rows.iter().map(|r| r[i]).sum::<f64>() / n as f64;
    let cov = |i: usize, j: usize| {
        let (a, b) = (mean(i), mean(j));
        rows.iter().map(|r| (r[i] - a) * (r[j] - b)).sum::<f64>() / n as f64
    };
    let sd = |i: usize| cov(i, i).sqrt();
    let link = |i: usize, j: usize| cov(i, j) / sd(i) / sd(j);
    let near = |a: f64, b: f64, tol: f64, what: &str| assert!((a - b).abs() < tol, "{what}: {a} against {b}");
    near(mean(0), 0.0, 1e-3, "growth is centred");
    near(sd(1), 0.04, 5e-4, "growth");
    near(sd(0), 0.04, 5e-4, "growth in the quarter still open");
    near(link(0, 1), 0.0, 0.02, "growth in one year says nothing of the next");
    // The margin's spread is the long-run one, so the first year's is narrower.
    near(sd(2), 0.02 * 0.8, 4e-4, "margin, first year");
    near(sd(4), 0.02 * (1.0 - 0.6f64.powi(10)).sqrt(), 3e-4, "margin, fifth year");
    near(link(2, 3), 0.8 * 0.6 / (0.64f64 + 0.36 * 0.64).sqrt(), 0.02, "margin persists");
    near(link(0, 2), 0.5, 0.02, "growth and margin move together");
    near(sd(5), 0.01, 2e-4, "discount rate");
    near(mean(6), at(&m, "TerminalGrowth"), 1e-4, "terminal growth");
    near(sd(6), 0.002, 5e-5, "terminal growth");
}

#[test]
fn more_uncertainty_gives_a_wider_band_and_the_seed_decides_the_draws() {
    let m = build("HD", 300.0);
    let a = m.simulate(&m.start, 4000, 1);
    let b = m.simulate(&m.start, 4000, 1);
    assert_eq!(a.values, b.values);
    assert_ne!(a.values, m.simulate(&m.start, 4000, 2).values);
    let wide = with(&m, &[("RiskGrowth", 2.0 * at(&m, "RiskGrowth")), ("RiskMargin", 2.0 * at(&m, "RiskMargin"))]);
    let w = m.simulate(&wide, 4000, 1);
    assert!(w.at(0.95) - w.at(0.05) > 1.4 * (a.at(0.95) - a.at(0.05)));
    assert!((a.at(0.5) / at(&m, "ValuePerShare") - 1.0).abs() < 0.1, "the middle of the band is near the plan");
    let p = a.at(0.3);
    assert!((a.above(p) - 0.7).abs() < 1e-3);
}

#[test]
fn the_drivers_shares_make_up_the_whole_spread() {
    // Growth and margin move together here, so squared correlations would count some of it twice.
    for t in ["AAPL", "NUE", "MSFT", "DAL", "NFLX", "JPM"] {
        let m = build(t, 60.0);
        let a = m.simulate(&m.start, 4000, 1);
        let (rest, named) = a.drivers.split_last().unwrap();
        assert_eq!((named.len(), rest.0), (4, "Everything else"));
        assert!(named.windows(2).all(|d| d[0].1 >= d[1].1) && a.drivers.iter().all(|d| (0.0..=1.0).contains(&d.1)), "{t} {:?}", a.drivers);
        assert!((a.drivers.iter().map(|d| d.1).sum::<f64>() - 1.0).abs() < 1e-9, "{t} {:?}", a.drivers);
    }
    // One source of uncertainty explains nearly all of it, and none explains nothing.
    let m = build("KO", 60.0);
    let only = with(&m, &[("RiskGrowth", 0.0), ("RiskMargin", 0.0), ("RiskTerminal", 0.0), ("RiskRate", 0.001)]);
    let d = m.simulate(&only, 4000, 1).drivers;
    assert!(d[0].0 == "Discount rate" && d[0].1 > 0.99 && d[1].1 < 1e-9, "{d:?}");
    let none = with(&m, &[("RiskGrowth", 0.0), ("RiskMargin", 0.0), ("RiskTerminal", 0.0), ("RiskRate", 0.0)]);
    assert!(m.simulate(&none, 100, 1).drivers.iter().all(|d| d.1 == 0.0));
}

#[test]
fn months_already_filed_are_not_shocked() {
    // A shock of ten points is ten points of the quarter left, or of the whole year where nothing is reported.
    let moved = |m: &CompanyModel| {
        let p = &m.forecast_labels[0];
        let s = with(m, &[(&format!("GrowthShock.{p}"), 0.10)]);
        v(m, &s, &format!("Revenue.{p}")) - at(m, &format!("Revenue.{p}"))
    };
    let m = build("KO", 60.0);
    assert!(close(moved(&m), 0.10 * at(&m, "Revenue.Q4 FY25"), 1e-9));
    let c = company("KO").as_of("2026-03-01".parse().unwrap());
    let s = tieout_data::Statements::from_company(&c, 10).unwrap();
    let m = CompanyModel::build(&c, &s, &market(60.0), &Default::default()).unwrap();
    assert!(m.rest.is_none() && close(moved(&m), 0.10 * at(&m, "Revenue.FY25"), 1e-9));
}

#[test]
fn two_betas_far_apart_widen_the_discount_rate() {
    // Test market: the regression says 1.07 with an error of 0.1; the industry, for a company with much debt, far more.
    for t in ["KO", "F", "DAL"] {
        let m = build(t, 60.0);
        let gap = (at(&m, "IndustryBeta") - at(&m, "RegressionBeta")).abs() / 2.0;
        let want = gap.max(0.1) * at(&m, "EquityPremium") * at(&m, "EquityShare");
        // The share of equity is measured without finance leases, before the model exists.
        assert!(close(at(&m, "RiskRate"), want, 0.1) || want.is_nan(), "{t}: {} against {want}", at(&m, "RiskRate"));
    }
}

#[test]
fn trials_without_a_value_are_counted_not_hidden() {
    let m = build("KO", 60.0);
    // Growth near the discount rate: some draws have no finite value.
    let s = with(&m, &[("TerminalGrowth", at(&m, "Wacc") - 0.005), ("RiskTerminal", 0.005)]);
    let r = m.simulate(&s, 2000, 1);
    assert!(r.failed > 100 && r.failed < 1000, "{}", r.failed);
    assert_eq!(r.failed + r.values.len(), 2000);
    let none = with(&m, &[("Price", f64::NAN), ("RiskFree", f64::NAN)]);
    let r = m.simulate(&none, 50, 1);
    assert_eq!((r.failed, r.values.len()), (50, 0));
    assert!(r.at(0.5).is_nan() && r.mean.is_nan() && r.above(1.0).is_nan());
    // A company that owes more than it is worth is worth nothing to its owners, never less.
    let deep = with(&m, &[("MarginShift", -0.28)]);
    let r = m.simulate(&deep, 2000, 1);
    assert!(r.worthless > 0 && r.values[0] == 0.0 && r.values.iter().filter(|x| **x == 0.0).count() == r.worthless);
}

#[test]
fn a_missing_year_does_not_pair_growth_with_another_years_margin() {
    // Margins move with growth in every year that gives both. The third year gives no profit.
    let growth = [0.10, -0.10, 0.30, 0.10, -0.10, 0.10, -0.10, 0.10];
    let margin = [0.06, 0.04, f64::NAN, 0.06, 0.04, 0.06, 0.04, 0.06];
    let years: Vec<_> = growth.iter().zip(&margin).map(|(&g, &m)| (Some(g), Some(m).filter(|m| !m.is_nan()))).collect();
    let r = spread_of(&years).unwrap();
    assert!(r.link > 0.89, "{}", r.link);
    // A year without growth, such as the first, says nothing about the link either.
    let mut later = years.clone();
    later[0].0 = None;
    assert!(spread_of(&later).unwrap().link > 0.89);
}

#[test]
fn spreads_come_from_the_companys_own_history() {
    // Worked by hand: deviations -1, 1, -1, 1 from a mean of 5.
    let years = |growth: &[f64], margin: &[f64]| -> Vec<(Option<f64>, Option<f64>)> { growth.iter().zip(margin).map(|(&g, &m)| (Some(g), Some(m))).collect() };
    let r = spread_of(&years(&[0.10, 0.20, 0.10, 0.20, 0.10], &[0.04, 0.06, 0.04, 0.06, 0.04])).unwrap();
    assert!((r.margin - 0.010954451150103323).abs() < 1e-15 && r.keep == 0.0);
    assert!((r.growth - 0.05477225575051661).abs() < 1e-15);
    assert!(r.link > 0.89, "growth and margin rise together: {}", r.link);
    assert!(spread_of(&years(&[0.1, 0.2], &[0.1, 0.2])).is_none(), "two years say nothing");
    for t in INDUSTRIAL {
        let m = build(t, 60.0);
        let (g, k, l) = (at(&m, "RiskGrowth"), at(&m, "RiskKeep"), at(&m, "RiskLink"));
        assert!(g > 0.0 && g <= 0.15 && at(&m, "RiskMargin") <= 0.10 && (0.0..=0.9).contains(&k) && l.abs() <= 0.9, "{t} {g} {k} {l}");
    }
}

// --- Credit ----------------------------------------------------------------------------

#[test]
fn altmans_score_separates_his_own_two_groups() {
    use tieout_engine::{Builder, Expr, Meta, Unit};
    // Altman (1968), table 1: the average ratios of 33 bankrupt and 33 surviving
    // manufacturers. He reports average scores of -0.29 and 5.02.
    let score = |x: [f64; 5]| {
        let mut b = Builder::new();
        let c = x.map(|v| Expr::from(b.input(Meta::new(format!("x{v}"), "x", Unit::Number), v)));
        let z = b.formula(Meta::new("z", "z", Unit::Number), tieout_models::weighted(c, tieout_models::ALTMAN_Z.map(Expr::from)));
        let m = b.build().unwrap();
        m.get(&m.state(), z)
    };
    assert!((score([-0.061, -0.626, -0.318, 0.401, 1.50]) - -0.29).abs() < 0.15);
    assert!((score([0.414, 0.355, 0.153, 2.477, 1.90]) - 5.02).abs() < 0.15);
}

#[test]
fn debt_at_capacity_is_covered_exactly_as_asked() {
    for t in INDUSTRIAL {
        let m = build(t, 60.0);
        let (ebit, rate) = (at(&m, "OperatingIncome.LTM"), at(&m, "CapacityRate"));
        let by_cover = at(&m, "CapacityByCoverage");
        assert!(close(ebit / (by_cover * rate), 2.5, 1e-12), "{t}: BBB starts at 2.5 times");
        assert!(close(by_cover.min(at(&m, "CapacityByLeverage")).max(0.0), at(&m, "DebtCapacity"), 1e-12));
        if t == "F" {
            // Ford's debt cannot be read from its filings, so nothing may be made of it.
            assert!(["Debt", "DebtRoom", "UnsecuredRecovery"].iter().all(|k| at(&m, k).is_nan()));
            continue;
        }
        assert!(close(at(&m, "DebtCapacity") - at(&m, "Debt"), at(&m, "DebtRoom"), 1e-12));
    }
}

#[test]
fn a_downside_of_nothing_is_the_plan() {
    for t in INDUSTRIAL {
        let m = build(t, 60.0);
        let s = with(&m, &[("DownsideRevenue", 0.0), ("DownsideMargin", 0.0), ("DownsideCapex", 0.0)]);
        let filed = tieout_data::Statements::from_company(&common::company(t), 10).unwrap();
        let begins = usize::from(filed.year_to_date().is_some_and(|c| (filed.column(c).end - m.year_end).num_days() > 170));
        for p in &m.forecast_labels[begins..] {
            for (a, b) in [("StressRevenue", "Revenue"), ("StressEbitda", "Ebitda")] {
                assert!(close(v(&m, &s, &format!("{a}.{p}")), v(&m, &s, &format!("{b}.{p}")), 1e-9), "{t} {p} {a}");
            }
        }
        // The default hurts, most in the first year not yet half reported, and is over after three.
        assert_eq!(begins == 0, m.model.find(&format!("StressLeft.{}", m.forecast_labels[0])).is_some(), "{t}");
        // Of a year that has begun, only what is not reported yet can fall.
        let open = |i: usize| m.rest.as_ref().filter(|_| i == 0).map_or(1.0, |r| at(&m, &format!("Revenue.{}", r.left)) / at(&m, &format!("Revenue.{}", r.year)));
        let gap = |i: usize| (1.0 - at(&m, &format!("StressRevenue.{}", m.forecast_labels[i])) / at(&m, &format!("Revenue.{}", m.forecast_labels[i]))) / open(i);
        let b = begins;
        assert!(gap(b) >= 0.1 - 1e-12 && gap(b) <= 0.3 + 1e-12 && close(gap(b + 1), gap(b) * 2.0 / 3.0, 1e-9) && gap(b + 3).abs() < 1e-12, "{t}");
        let worst = at(&m, "WorstCoverage");
        assert!(worst <= 100.0 || (t == "F" && worst.is_nan()), "{t}: only Ford, whose debt is not known, has no cover to speak of");
    }
}

#[test]
fn a_downturn_next_year_starts_from_what_was_last_reported() {
    // Nine months in, HCA has bought back $6.6bn and borrowed more. The plan does not know that.
    let m = build("HCA", 400.0);
    assert!(close(at(&m, "StressOpeningDebt"), at(&m, "ShortDebt.9M FY26") + at(&m, "LongDebt.9M FY26"), 1e-12));
    assert!(close(at(&m, "StressOpeningCash"), at(&m, "Cash.9M FY26"), 1e-12));
    assert!(at(&m, "StressOpeningDebt") > 50e9 && at(&m, "LongDebt.FY25") < 47e9);
    // Ford's debt cannot be read, so what a downturn would do to it is not known until it is typed.
    let m = build("F", 12.0);
    assert!(at(&m, "StressOpeningDebt").is_nan() && at(&m, "CashNeed").is_nan() && at(&m, "WorstCoverage").is_nan());
    let s = with(&m, &[("Debt", 150e9)]);
    assert!(v(&m, &s, "StressOpeningDebt") == 150e9 && v(&m, &s, "WorstCoverage").is_finite());
}

#[test]
fn a_downturn_counts_what_was_bought_back_and_borrowed_before_it() {
    // Three months into the year: the buybacks and loans of that quarter have happened.
    for t in ["MSFT", "AAPL", "COST"] {
        let m = build(t, 60.0);
        let s = tieout_data::Statements::from_company(&common::company(t), 10).unwrap();
        let Some(c) = s.year_to_date().filter(|&c| (s.column(c).end - m.year_end).num_days() < 170) else { continue };
        let of = |l: tieout_data::Line, c| s.value(l, c).map_or(0.0, |v| v.to_string().parse::<f64>().unwrap());
        use tieout_data::Line::*;
        let debt = |c| of(ShortDebt, c) + of(LongDebt, c);
        let bought = of(Buybacks, c);
        assert!(bought < -1e8, "{t}");
        let p = &m.forecast_labels[0];
        assert!(close(at(&m, &format!("StressFiled.{p}")), bought + debt(c) - debt(s.last_annual()), 1e-9), "{t}");
        assert!(close(at(&m, "StressOpeningDebt"), debt(c), 1e-9), "{t}");
    }
}

#[test]
fn cash_in_the_downside_adds_up_and_never_falls_below_its_floor() {
    // Ford is left out: its debt is not known.
    for t in INDUSTRIAL.into_iter().filter(|t| *t != "F") {
        let m = build(t, 60.0);
        for s in [m.start.clone(), with(&m, &[("DownsideRevenue", 0.6), ("DownsideMargin", 0.3)])] {
            let (mut cash, mut drawn) = (v(&m, &s, "StressOpeningCash"), 0.0);
            let floor = v(&m, &s, "MinimumCash").min(cash);
            for p in m.forecast_labels.iter().filter(|p| m.model.find(&format!("StressCash.{p}")).is_some()) {
                let [c, d, f] = ["StressCash", "StressBorrowing", "StressFlow"].map(|k| v(&m, &s, &format!("{k}.{p}")));
                assert!((c - cash - (f + d - drawn)).abs() < 1.0, "{t} {p}");
                assert!(c >= floor - 1.0 && d >= 0.0, "{t} {p}: {c} against {floor}");
                (cash, drawn) = (c, d);
            }
            assert!(v(&m, &s, "CashNeed") >= drawn);
        }
    }
}

#[test]
fn the_waterfall_pays_out_what_there_is_in_order() {
    for t in INDUSTRIAL.into_iter().filter(|t| *t != "F") {
        let m = build(t, 60.0);
        for edits in [vec![], vec![("SecuredDebt", 0.4 * at(&m, "Debt")), ("DistressMultiple", 0.6)], vec![("DistressMultiple", 60.0)]] {
            let s = with(&m, &edits);
            let g = |k: &str| v(&m, &s, k);
            let paid = g("AdminCosts") + g("PaidSecured") + g("PaidUnsecured") + g("LeftForOwners");
            assert!(close(paid, g("DistressValue"), 1e-12), "{t}");
            let whole = |a: &str, b: &str| (g(a) - g(b)).abs() <= 1e-9 * g(b).abs();
            assert!(g("PaidUnsecured") == 0.0 || whole("PaidSecured", "SecuredClaim"), "{t}: secured first");
            assert!(g("LeftForOwners") == 0.0 || whole("PaidUnsecured", "UnsecuredClaims"), "{t}: owners last");
        }
    }
}

#[test]
fn a_company_in_trouble_reads_as_one() {
    // Delta as its lenders saw it in early 2021: a loss before depreciation.
    let c = company("DAL").as_of("2021-02-28".parse().unwrap());
    let s = tieout_data::Statements::from_company(&c, 10).unwrap();
    let m = CompanyModel::build(&c, &s, &market(40.0), &Default::default()).unwrap();
    assert_eq!(m.last_actual, "FY20");
    assert!(at(&m, "Ebitda.FY20") < 0.0);
    assert_eq!(at(&m, "DebtCapacity"), 0.0);
    assert!(at(&m, "DebtToEbitda.FY20").is_nan(), "debt over a loss is not a low multiple");
    assert!(at(&m, "EbitdaCoverage.FY20") < 0.0);
    assert!(at(&m, "AltmanZ2") < 1.1 && at(&m, "AltmanZ") < 1.81);
    assert_eq!(m.rating(at(&m, "InterestCoverage")), Some("D2/D"));
}

#[test]
fn without_debt_there_is_nothing_to_cover() {
    let m = build("KO", 60.0);
    let mut s = m.start.clone();
    let debt: Vec<_> = m.model.ids().filter(|&c| m.model.cell(c).key.starts_with("DebtRate.")).map(|c| (c, 0.0)).collect();
    m.model.set(&mut s, &debt);
    let p = &m.forecast_labels[1];
    assert_eq!(v(&m, &s, &format!("InterestExpense.{p}")), 0.0);
    assert_eq!(v(&m, &s, &format!("EbitdaCoverage.{p}")), 100.0, "nothing to pay is the best cover, as on the Capital screen");
}

#[test]
fn a_loss_is_not_covered_just_because_there_is_no_interest() {
    // Delta in early 2021 as if it had never borrowed: no debt, and a large operating loss.
    let c = common::company_without_words("DAL", &["Interest", "Debt", "Borrow", "Notes", "FinanceLease", "CapitalLease"]).as_of("2021-02-28".parse().unwrap());
    let s = tieout_data::Statements::from_company(&c, 10).unwrap();
    let m = CompanyModel::build(&c, &s, &market(40.0), &Default::default()).unwrap();
    assert!(at(&m, "OperatingIncome.LTM") < 0.0 && at(&m, "Debt") == 0.0 && at(&m, "CoverageInterest") == 0.0);
    assert!(at(&m, "InterestCoverage").is_nan(), "{}", at(&m, "InterestCoverage"));
    assert_eq!(m.rating(at(&m, "InterestCoverage")), None);
    assert!(at(&m, "Wacc").is_finite(), "it can still be valued: with no debt the spread has no weight");
    assert_eq!(at(&m, "DebtSpread"), 0.19);
}

// --- Options ------------------------------------------------------------------------------

use tieout_models::Lattice;

/// Black and Scholes with a payout, for checking the lattice against. The normal
/// distribution is integrated by Simpson's rule, so nothing is shared with the app.
fn formula(l: &Lattice, strike: f64, call: bool) -> f64 {
    let cdf = |x: f64| {
        let (a, n) = (-12.0, 4000);
        let h = (x - a) / n as f64;
        let f = |z: f64| (-z * z / 2.0).exp() / (2.0 * std::f64::consts::PI).sqrt();
        (0..=n).map(|i| f(a + h * i as f64) * if i == 0 || i == n { 1.0 } else if i % 2 == 1 { 4.0 } else { 2.0 }).sum::<f64>() * h / 3.0
    };
    let sd = l.volatility * l.years.sqrt();
    let d1 = ((l.value / strike).ln() + (l.rate - l.payout + l.volatility.powi(2) / 2.0) * l.years) / sd;
    let (s, k) = (l.value * (-l.payout * l.years).exp(), strike * (-l.rate * l.years).exp());
    if call { s * cdf(d1) - k * cdf(d1 - sd) } else { k * cdf(sd - d1) - s * cdf(-d1) }
}

#[test]
fn options_match_published_examples() {
    let l = |value, rate, payout, volatility, years| Lattice { value, rate, payout, volatility, years, steps: 2000 };
    // Damodaran, Investment Valuation, 3rd ed.: illustrations 28.1, 28.2 and 29.4.
    for (l, strike, call, want, near) in [
        (l(33.5, 0.05, 0.20, 0.42, 5.0), 50.0, true, 1.019, 0.002),
        (l(3422.0, 0.067, 0.0589, 0.224f64.sqrt(), 17.0), 2875.0, true, 907.0, 2.0),
        (l(480.0, 0.05, 0.0333, 0.25, 5.0), 400.0, false, 40.09, 0.05),
    ] {
        let v = l.price(false, |v| if call { v - strike } else { strike - v }).value;
        assert!((v - want).abs() < near, "{v} against {want}");
        assert!((v - formula(&l, strike, call)).abs() < 0.002 * want, "{v}");
    }
    // Hull, Options, Futures and Other Derivatives: a five-step American put worth 4.49.
    let put = Lattice { value: 50.0, rate: 0.10, payout: 0.0, volatility: 0.40, years: 5.0 / 12.0, steps: 5 };
    assert!((put.price(true, |v| 50.0 - v).value - 4.49).abs() < 0.005);
}

#[test]
fn being_able_to_choose_never_costs_anything() {
    for (value, payout, volatility) in [(80.0, 0.0, 0.2), (100.0, 0.08, 0.3), (130.0, 0.03, 0.6)] {
        let l = Lattice { value, rate: 0.04, payout, volatility, years: 5.0, steps: 500 };
        let (grow, close) = (|v: f64| 0.3 * v - 30.0, |v: f64| 90.0 - v);
        let [g, c, b] = [l.price(true, grow), l.price(true, close), l.price(true, |v| grow(v).max(close(v)))];
        assert!(g.value >= l.price(false, grow).value - 1e-9 && g.value >= grow(value) && c.value >= close(value));
        assert!(b.value >= g.value.max(c.value) - 1e-9 && b.value <= g.value + c.value + 1e-9);
        // Close below one edge and expand above the other.
        let (_, low, high) = b.edges[400];
        assert!(low < 90.0 && (payout == 0.0 || high > 100.0 && low < high), "{low} {high}");
    }
    assert!(Lattice { value: 1.0, rate: 0.04, payout: 0.0, volatility: f64::NAN, years: 1.0, steps: 9 }.price(true, |v| v).value.is_nan());
}

#[test]
fn a_companys_options_follow_its_own_model() {
    for t in INDUSTRIAL {
        let m = build(t, 60.0);
        let Some(o) = m.options(&m.start) else { panic!("{t}") };
        if at(&m, "EnterpriseValue") <= 0.0 || at(&m, "OptionVolatility").is_nan() {
            assert!(o.expand.value.is_nan(), "{t}");
            continue;
        }
        assert!(o.expand.value > 0.0 && !o.expand.now, "{t}: {:?}", o.expand.value);
        assert!(o.both.value <= o.expand.value + o.abandon.value + 1.0, "{t}");
        assert!(o.waiting >= -1.0 && close(o.business, at(&m, "EnterpriseValue"), 1e-12), "{t}");
        // More doubt makes a choice worth more.
        let s = with(&m, &[("ShareVolatility", 0.5)]);
        assert!(m.options(&s).unwrap().expand.value > o.expand.value, "{t}");
    }
    let m = build("KO", 60.0);
    assert!(m.options(&with(&m, &[("ShareVolatility", f64::NAN)])).unwrap().expand.value.is_nan());
    assert!(m.options(&with(&m, &[("SellFixed", f64::NAN)])).unwrap().both.value.is_nan());
    assert!(build("JPM", 300.0).options(&build("JPM", 300.0).start).is_none());
}

// --- Hindcast -----------------------------------------------------------------------------

use tieout_models::Hindcast;

#[test]
fn old_forecasts_know_nothing_filed_later() {
    let whole = common::company("KO");
    let all = Hindcast::new(&whole).unwrap();
    let v = all.vintages.iter().find(|v| v.year == 2018).unwrap();
    // Forget everything after the next report: the forecast from 2018 is the same to the last bit.
    let next = all.vintages.iter().find(|v| v.year == 2019).unwrap().filed;
    let cut = Hindcast::new(&whole.as_of(next)).unwrap();
    let w = cut.vintages.iter().find(|v| v.year == 2018).unwrap();
    assert_eq!((w.points.len(), v.points.len()), (1, 5));
    for (a, b) in [(w.points[0].revenue, v.points[0].revenue), (w.points[0].margin, v.points[0].margin)] {
        assert_eq!((a.forecast.to_bits(), a.actual.to_bits(), a.band.0.to_bits()), (b.forecast.to_bits(), b.actual.to_bits(), b.band.0.to_bits()));
    }
    // Coca-Cola first reported 2018 revenue of $31,856m and later changed it to $34,300m.
    assert_eq!(v.revenue, 31_856e6);
    assert!(all.vintages.last().unwrap().points.is_empty());
    assert!(Hindcast::new(&whole.as_of(all.vintages[2].filed)).unwrap_err().contains("fewer than three"));
}

#[test]
fn the_hindcast_tests_the_forecast_the_app_would_have_made() {
    use tieout_data::market::*;
    // Fast growers get ten forecast years, which fade more slowly than five.
    let c = common::company("GOOGL");
    let h = Hindcast::new(&c).unwrap();
    // A band can hold every result by being wide, so its width is told too.
    for x in &h.horizons {
        assert!(x.revenue.width > 0.0 && x.margin.width > 0.0 && x.margin.width < 2.0, "{x:?}");
    }
    let v = h.vintages.iter().find(|v| v.points.len() == 5).unwrap();
    let then = c.as_of(v.filed);
    let s = tieout_data::Statements::from_company(&then, 10).unwrap();
    let (date, y) = tieout_data::yields::ten_year(v.filed).unwrap();
    let curve = Observed { value: Curve { date, points: vec![(10.0, y)] }, source: "test".into(), as_of: None, stale: false };
    let m = CompanyModel::build(&then, &s, &MarketInputs { curve: Some(curve), ..Default::default() }, &Default::default()).unwrap();
    assert_eq!(m.forecast_labels.len(), 10);
    for (p, l) in v.points.iter().zip(&m.forecast_labels) {
        assert_eq!(p.revenue.forecast, at(&m, &format!("Revenue.{l}")), "{l}");
    }
}

#[test]
fn a_year_end_that_drifts_neither_repeats_nor_skips_a_year() {
    let d = |s: &str| s.parse::<chrono::NaiveDate>().unwrap();
    let ends = ["2018-06-30", "2019-06-29", "2020-06-27", "2021-07-03", "2022-07-02", "2023-07-01", "2024-06-29", "2025-06-28"];
    let years: Vec<i32> = ends.iter().map(|e| tieout_models::fiscal_year(2025, d("2025-06-28"), d(e))).collect();
    assert_eq!(years, (2018..=2025).collect::<Vec<_>>());
}

#[test]
fn hindcast_errors_are_what_they_say() {
    for t in ["KO", "DAL", "WMT", "JPM", "AAPL"] {
        let h = Hindcast::new(&common::company(t)).unwrap();
        assert!(h.horizons.len() == 5 && h.horizons[0].count >= 10, "{t}: {:?}", h.horizons.iter().map(|h| h.count).collect::<Vec<_>>());
        assert!(h.vintages.windows(2).all(|w| w[1].year == w[0].year + 1), "{t}: no year is left out");
        let mut miss: Vec<f64> = h.vintages.iter().flat_map(|v| v.points.first()).map(|p| p.revenue.forecast / p.revenue.actual - 1.0).collect();
        miss.sort_by(f64::total_cmp);
        let n = miss.len();
        let middle = (miss[(n - 1) / 2] + miss[n / 2]) / 2.0;
        assert!((h.horizons[0].revenue.bias - middle).abs() < 1e-12, "{t}");
        for h in &h.horizons {
            assert!((0.0..=1.0).contains(&h.revenue.inside) && h.revenue.typical >= h.revenue.bias.abs() - 1e-12, "{t}");
        }
        // Forecasts made further ahead have wider bands.
        let p = &h.vintages[3].points;
        assert!(p[4].revenue.band.1 / p[4].revenue.forecast > p[0].revenue.band.1 / p[0].revenue.forecast, "{t}");
    }
    assert!(Hindcast::new(&common::company("O")).is_err());
}

#[test]
fn past_yields_are_the_ones_published_by_then() {
    let y = |d: &str| tieout_data::yields::ten_year(d.parse().unwrap());
    assert_eq!(y("2024-12-31").unwrap().1, 0.0458);
    // New Year's Day has none, so the last one before it counts.
    assert_eq!(y("2025-01-01").unwrap(), ("2024-12-31".parse().unwrap(), 0.0458));
    assert!(y("2008-01-01").is_none());
}
