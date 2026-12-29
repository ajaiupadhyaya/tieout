mod common;
use common::*;
use tieout_engine::{Builder, CellId, Expr, Kind, Meta, State, Unit, sum};
use tieout_models::{CompanyModel, Options, dcf};

fn v(m: &CompanyModel, s: &State, key: &str) -> f64 {
    m.model.get(s, m.model.find(key).unwrap_or_else(|| panic!("no cell {key}")))
}
fn has(m: &CompanyModel, key: &str) -> bool {
    m.model.find(key).is_some()
}

/// Everything that must hold in any forecast, whatever the assumptions.
fn check_identities(m: &CompanyModel, s: &State, what: &str) {
    for (i, p) in m.forecast_labels.iter().enumerate() {
        let g = |k: &str| v(m, s, &format!("{k}.{p}"));
        let assets = g("TotalAssets");
        assert!(assets.is_finite(), "{what} {p}: no total assets");
        // Rounding in the last filed balance sheet may leave a constant of a few million.
        let allowed = 3e6f64.max(assets.abs() * 1e-12);
        assert!((assets - g("TotalLiabilitiesEquity")).abs() <= allowed, "{what} {p}: out of balance by {}", assets - g("TotalLiabilitiesEquity"));
        let before = if i == 0 { m.last_actual.clone() } else { m.forecast_labels[i - 1].clone() };
        let flows = g("OperatingCash") + g("InvestingCash") + g("FinancingCash") + g("CashBridge");
        assert!(close(v(m, s, &format!("Cash.{before}")) + flows, g("Cash"), 1e-9), "{what} {p}: cash does not roll");
        assert!(g("Cash") + allowed >= v(m, s, "MinimumCash"), "{what} {p}: minimum cash not funded");
        assert!(g("Revolver") >= 0.0, "{what} {p}: negative revolver");
        // A negative buyback rate is a share issue, which is allowed.
        assert!(g("Buybacks") <= 0.0 || g("BuybackRate") < 0.0, "{what} {p}: buybacks {}", g("Buybacks"));
    }
}

#[test]
fn every_industrial_company_builds_and_balances() {
    for t in INDUSTRIAL {
        let m = build(t, 100.0);
        assert!(m.model.loop_errors(&m.start).is_empty(), "{t}: {:?}", m.model.loop_errors(&m.start));
        check_identities(&m, &m.start, t);
    }
}

#[test]
fn identities_survive_random_edits() {
    for t in ["KO", "NFLX", "DAL", "HCA", "F", "UNP"] {
        let m = build(t, 80.0);
        let inputs: Vec<CellId> = m.model.ids().filter(|&c| m.model.cell(c).kind == Kind::Input && m.model.cell(c).unit == Unit::Percent && m.model.cell(c).period.is_some()).collect();
        let mut s = m.start.clone();
        let mut x = 88172645463325252u64;
        for round in 0..60 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            let c = inputs[(x % inputs.len() as u64) as usize];
            let shock = ((x >> 32) % 200) as f64 / 1000.0 - 0.1;
            let to = m.model.get(&s, c) + shock;
            m.model.set(&mut s, &[(c, to)]);
            if m.model.loop_errors(&s).is_empty() {
                check_identities(&m, &s, &format!("{t} edit {round}"));
            }
        }
    }
}

/// Free cash flow, as valued, must be the same money that the cash flow statement
/// hands to lenders and owners, once financing income and costs are set aside.
#[test]
fn free_cash_flow_reconciles_to_the_cash_flow_statement() {
    for t in INDUSTRIAL {
        let m = build(t, 100.0);
        for p in &m.forecast_labels {
            let g = |k: &str| if has(&m, &format!("{k}.{p}")) { v(&m, &m.start, &format!("{k}.{p}")) } else { 0.0 };
            let statement = g("OperatingCash") + g("Capex");
            // Tax in the statement is on pre-tax profit; tax in free cash flow is on operating income.
            let tax_gap = g("IncomeTax") - g("OperatingTax");
            let financing = g("InterestIncome") - g("InterestExpense") + g("OtherIncomeFull") + g("FiledAfterTax") - tax_gap;
            let stock = g("StockComp");
            assert!(close(g("FreeCashFlow") + financing + stock, statement, 1e-9), "{t} {p}: {} vs {statement}", g("FreeCashFlow") + financing + stock);
        }
    }
}

/// With clean articulation, discounting what owners receive and discounting residual
/// income give the same answer, for any discount rate and any horizon.
#[test]
fn residual_income_equals_discounted_payouts() {
    for t in INDUSTRIAL {
        let m = build(t, 100.0);
        let ke = 0.09;
        let book0 = v(&m, &m.start, &format!("ParentEquity.{}", m.last_actual));
        let (mut book, mut payouts, mut residual, mut df) = (book0, 0.0, 0.0, 1.0);
        for p in &m.forecast_labels {
            let g = |k: &str| if has(&m, &format!("{k}.{p}")) { v(&m, &m.start, &format!("{k}.{p}")) } else { 0.0 };
            df /= 1.0 + ke;
            // Stock compensation is new equity issued, so it nets against what owners receive.
            payouts += df * -(g("Dividends") + g("Buybacks") + g("StockComp"));
            residual += df * (g("NetIncome") + g("EquityBridge") - ke * book);
            book = g("ParentEquity");
        }
        assert!(close(payouts + df * book, book0 + residual, 1e-9), "{t}: {} vs {}", payouts + df * book, book0 + residual);
    }
}

/// Four routes to one value: free cash flow at the weighted cost of capital, unlevered
/// value plus tax shields, cash to equity, and residual income. Leverage is a constant
/// share of value, so one set of rates is right for every year.
#[test]
fn four_methods_agree() {
    let (ku, kd, tax, lev, g) = (0.09, 0.055, 0.25, 0.3, 0.025);
    let wacc = ku - lev * tax * kd;
    let ke = ku + (ku - kd) * lev / (1.0 - lev);
    assert!(close(wacc, (1.0 - lev) * ke + lev * kd * (1.0 - tax), 1e-12));
    // Six years of uneven flows, then growth for ever.
    let nopat = [100.0, 118.0, 131.0, 139.0, 150.0, 155.0];
    let invest = [60.0, 45.0, 70.0, 20.0, 35.0, 0.25 * 155.0];
    let n = nopat.len();
    let ronic = 0.10;
    let terminal = nopat[n - 1] * (1.0 + g) * (1.0 - g / ronic) / (wacc - g);

    // 1. Production code.
    let mut b = Builder::new();
    let rate = b.input(Meta::new("w", "", Unit::Percent), wacc);
    let growth = b.input(Meta::new("g", "", Unit::Percent), g);
    let r = b.input(Meta::new("r", "", Unit::Percent), ronic);
    let last = b.input(Meta::new("n", "", Unit::Money), nopat[n - 1]);
    let flows: Vec<_> = (0..n).map(|i| (Expr::Num(nopat[i] - invest[i]), Expr::Num(i as f64 + 1.0))).collect();
    let tv = b.formula(Meta::new("tv", "", Unit::Money), dcf::terminal_value(last.into(), growth.into(), r.into(), rate.into(), 0.0.into()));
    let pv = b.formula(Meta::new("pv", "", Unit::Money), sum(flows.into_iter().map(|(f, t)| f * dcf::discount(rate, t))));
    let ev = b.formula(Meta::new("ev", "", Unit::Money), pv + tv * dcf::discount(rate, n as f64));
    let m = b.build().unwrap();
    let value = m.get(&m.state(), ev);
    assert!(close(m.get(&m.state(), tv), terminal, 1e-12));

    // The path of firm value, which sets debt each year.
    let mut firm = vec![0.0; n + 1];
    firm[n] = terminal;
    for i in (0..n).rev() {
        firm[i] = (firm[i + 1] + nopat[i] - invest[i]) / (1.0 + wacc);
    }
    assert!(close(value, firm[0], 1e-12));
    let debt: Vec<f64> = firm.iter().map(|v| v * lev).collect();

    // 2. Unlevered flows and tax shields, both at the unlevered rate because debt follows value.
    let mut apv = 0.0;
    for i in 0..n {
        apv += (nopat[i] - invest[i] + tax * kd * debt[i]) / (1.0 + ku).powi(i as i32 + 1);
    }
    let after = nopat[n - 1] * (1.0 + g) * (1.0 - g / ronic) + tax * kd * debt[n];
    apv += after / (ku - g) / (1.0 + ku).powi(n as i32);
    assert!(close(apv, value, 1e-12), "{apv} {value}");

    // 3. Cash to equity, and 4. residual income on an arbitrary opening book.
    let (mut equity, mut residual, mut book) = (0.0, 0.0, 400.0);
    for i in 0..n {
        let df = (1.0 + ke).powi(-(i as i32 + 1));
        let earnings = nopat[i] - (1.0 - tax) * kd * debt[i];
        let cash = earnings - invest[i] + debt[i + 1] - debt[i];
        equity += cash * df;
        residual += (earnings - ke * book) * df;
        book += earnings - cash;
    }
    let end = firm[n] * (1.0 - lev) * (1.0 + ke).powi(-(n as i32));
    equity += end;
    residual += 400.0 + end - book * (1.0 + ke).powi(-(n as i32));
    assert!(close(equity + debt[0], value, 1e-12), "{} {value}", equity + debt[0]);
    assert!(close(residual + debt[0], value, 1e-12), "{} {value}", residual + debt[0]);
}

/// Damodaran, two-stage FCFF model, `fcff2st.xls` as published with its example inputs
/// (pages.stern.nyu.edu/~adamodar/pc/fcff2st.xls, read 23 December 2026).
#[test]
fn matches_published_two_stage_example() {
    let (ebit, tax, capex, dep, revenue, wc) = (5186.0, 0.2849, 2152.0, 1228.0, 16701.0, 3755.0);
    let equity = 125.5 * 993.57;
    let share = equity / (equity + 1822.0);
    let wacc = share * (0.053 + 0.8 * 0.055) + (1.0 - share) * 0.055 * (1.0 - tax);
    let growth: f64 = 0.275_295_716_724_816_34 * 0.383_712_201_719_041_4;
    let mut b = Builder::new();
    let w = b.input(Meta::new("w", "", Unit::Percent), wacc);
    let mut value = vec![];
    for t in 1..=5 {
        let up = (1.0 + growth).powi(t);
        let change = revenue * (wc / revenue) * up * growth / (1.0 + growth);
        let flow = (ebit * (1.0 - tax) - (capex - dep)) * up - change;
        value.push(Expr::Num(flow) * dcf::discount(w, t as f64));
    }
    let last = ebit * (1.0 - tax) * (1.0 + growth).powi(5);
    let tv = dcf::terminal_value(last.into(), 0.06.into(), 0.12.into(), w.into(), 0.0.into());
    value.push(tv * dcf::discount(w, 5.0));
    let firm = b.formula(Meta::new("firm", "", Unit::Money), sum(value));
    let m = b.build().unwrap();
    let got = m.get(&m.state(), firm);
    assert!((got - 69_175.152334).abs() < 1e-3, "{got}");
}

#[test]
fn value_is_an_error_when_growth_reaches_the_discount_rate() {
    let m = build("KO", 90.0);
    let mut s = m.start.clone();
    let k = &m.keys;
    assert!(m.model.get(&s, k.value).is_finite());
    let wacc = m.model.get(&s, k.wacc);
    m.model.set(&mut s, &[(k.terminal_growth, wacc)]);
    assert!(m.model.get(&s, k.value).is_nan());
    m.model.set(&mut s, &[(k.terminal_growth, wacc + 0.01)]);
    assert!(m.model.get(&s, k.value).is_nan());
}

#[test]
fn loss_maker_has_sane_defaults() {
    let m = build("F", 13.0);
    for c in m.model.ids().filter(|&c| m.model.cell(c).kind == Kind::Input && m.model.cell(c).unit == Unit::Percent) {
        let x = m.model.get(&m.start, c);
        assert!(x.is_nan() || x.abs() <= 2.0, "{} = {x}", m.model.cell(c).key);
    }
    let p = &m.forecast_labels[0];
    let rate = v(&m, &m.start, &format!("TaxRate.{p}"));
    assert!((0.0..=0.35).contains(&rate), "{rate}");
    assert!(m.warnings.iter().any(|w| w.contains("finance")), "{:?}", m.warnings);
}

#[test]
fn loss_earns_no_refund_and_shelters_later_profit() {
    let m = build("KO", 90.0);
    let mut s = m.start.clone();
    let [a, b] = [&m.forecast_labels[0], &m.forecast_labels[1]];
    let other = m.model.find(&format!("OtherNonOperating.{a}")).unwrap();
    m.model.set(&mut s, &[(other, -200e9)]);
    assert!(v(&m, &s, &format!("PretaxIncome.{a}")) < 0.0);
    assert_eq!(v(&m, &s, &format!("IncomeTax.{a}")), v(&m, &s, "IncomeTax.9M FY26"));
    let rate = v(&m, &s, &format!("TaxRate.{b}"));
    let pretax = v(&m, &s, &format!("PretaxIncome.{b}"));
    // At most 80% of a year's profit can be sheltered.
    assert!(close(v(&m, &s, &format!("IncomeTax.{b}")), rate * pretax * 0.2, 1e-9));
    check_identities(&m, &s, "loss");
}

#[test]
fn reverse_dcf_round_trips() {
    let m = build("KO", 90.0);
    let base = m.model.get(&m.start, m.keys.value);
    for target in [base * 0.8, base * 1.3] {
        let mut s = m.start.clone();
        m.model.set(&mut s, &[(m.keys.price, target)]);
        let implied = m.implied(&s);
        for (cell, x) in [(m.keys.growth_shift, implied.growth), (m.keys.margin_shift, implied.margin)] {
            let x = x.unwrap();
            let mut t = s.clone();
            m.model.set(&mut t, &[(cell, x)]);
            assert!(close(m.model.get(&t, m.keys.value), target, 1e-7), "{}", m.model.cell(cell).key);
        }
    }
}

#[test]
fn sensitivity_bars_are_full_recalculations() {
    let m = build("KO", 90.0);
    let bars = m.sensitivities(&m.start);
    assert!(bars.len() >= 5);
    assert!(bars.windows(2).all(|w| w[0].spread() >= w[1].spread()), "largest first");
    let w = bars.iter().find(|b| b.cell == m.keys.wacc_shift).unwrap();
    assert!(w.down > m.model.get(&m.start, m.keys.value) && w.up < m.model.get(&m.start, m.keys.value));
    // A lower discount rate helps more than a higher one hurts.
    let now = m.model.get(&m.start, m.keys.value);
    assert!(w.down - now > now - w.up);
}

#[test]
fn missing_market_data_leaves_a_named_gap() {
    let c = company("KO");
    let s = tieout_data::Statements::from_company(&c, 10).unwrap();
    let mut market = market(90.0);
    market.quote = None;
    market.equity_premium = None;
    let m = CompanyModel::build(&c, &s, &market, &Options::default()).unwrap();
    assert!(m.model.get(&m.start, m.keys.value).is_nan());
    let need: Vec<_> = m.missing(&m.start).iter().map(|&c| m.model.cell(c).label.clone()).collect();
    assert!(need.iter().any(|l| l.contains("Share price")) && need.iter().any(|l| l.contains("premium")), "{need:?}");
    // Typing the figures in is enough to finish the model.
    let mut st = m.start.clone();
    m.model.set(&mut st, &[(m.keys.price, 90.0), (m.model.find("EquityPremium").unwrap(), 0.0397)]);
    assert!(m.model.get(&st, m.keys.value).is_finite());
}

#[test]
fn trusts_are_refused_with_a_reason_but_keep_their_filings() {
    for t in ["O"] {
        let c = company(t);
        let s = tieout_data::Statements::from_company(&c, 10).unwrap();
        let e = CompanyModel::build(&c, &s, &market(100.0), &Options::default()).err().unwrap();
        assert!(e.to_string().len() > 20, "{e}");
        let b = tieout_models::Book::filings(&c, &s).unwrap();
        assert_eq!(b.sheets.len(), 1);
        let assets = b.model.find(&format!("TotalAssets.{}", b.last_actual)).unwrap();
        assert!(b.model.get(&b.start, assets) > 1e10 && !b.sources[&assets].facts.is_empty());
    }
}

#[test]
fn filed_cells_trace_to_a_filing() {
    let m = build("KO", 90.0);
    let c = m.model.find(&format!("Revenue.{}", m.last_actual)).unwrap();
    assert_eq!(m.model.cell(c).kind, Kind::Filed);
    let o = &m.sources[&c];
    assert_eq!(o.facts[0].accn.len(), 20);
}

#[test]
fn terminal_growth_default_never_exceeds_the_risk_free_rate() {
    let c = company("KO");
    let s = tieout_data::Statements::from_company(&c, 10).unwrap();
    let mut mk = market(90.0);
    mk.curve.as_mut().unwrap().value.points = vec![(10.0, 0.012)];
    let m = CompanyModel::build(&c, &s, &mk, &Options::default()).unwrap();
    assert_eq!(m.model.get(&m.start, m.keys.terminal_growth), 0.012);
    let m = build("KO", 90.0);
    assert_eq!(m.model.get(&m.start, m.keys.terminal_growth), 0.025);
}

/// Coca-Cola sold a bottler during 2026. The sale left working capital lower and cash
/// higher; the forecast must not spend that cash buying the bottler back.
#[test]
fn rest_of_year_does_not_reverse_what_has_already_happened() {
    for t in ["KO", "HD", "WMT", "MSFT"] {
        let m = build(t, 90.0);
        let p = &m.forecast_labels[0];
        if !has(&m, &format!("FlowReported.{p}")) {
            continue;
        }
        let g = |k: &str| v(&m, &m.start, &format!("{k}.{p}"));
        let left = g("FlowAhead") / g("FreeCashFlow");
        assert!((-0.2..1.2).contains(&left), "{t}: {left} of the year's cash flow is still to come");
    }
}

/// Outside owners of HCA's hospitals take about a tenth of profit; book value is far less.
#[test]
fn minorities_are_worth_at_least_their_share_of_profit() {
    let m = build("HCA", 500.0);
    let g = |k: &str| v(&m, &m.start, k);
    let share = g("MinorityShare");
    assert!((0.05..0.2).contains(&share), "{share}");
    let whole = g("EnterpriseValue") + g("BridgeAssets") - g("Debt");
    assert!(close(g("BridgeMinority"), share * whole, 1e-9));
    // Where the share of profit is trivial, book value stands.
    let m = build("KO", 90.0);
    let latest = m.sheets[0].columns.iter().rev().find_map(|p| m.model.find(&format!("MinorityEquity.{p}")).filter(|_| m.model.find(&format!("Cash.{p}")).is_some())).unwrap();
    assert_eq!(v(&m, &m.start, "BridgeMinority"), m.model.get(&m.start, latest));
}

#[test]
fn few_firms_in_an_industry_lower_its_weight() {
    let c = company("XOM");
    let s = tieout_data::Statements::from_company(&c, 10).unwrap();
    let mut mk = market(150.0);
    let weight = |mk: &tieout_data::market::MarketInputs| {
        let m = CompanyModel::build(&c, &s, mk, &Options::default()).unwrap();
        m.model.get(&m.start, m.model.find("BetaWeight").unwrap())
    };
    assert_eq!(weight(&mk), 1.0);
    mk.industry.as_mut().unwrap().value.firms = 4.0;
    assert_eq!(weight(&mk), 0.5);
}

#[test]
fn margin_lever_moves_operating_income_by_that_share_of_revenue() {
    for t in INDUSTRIAL {
        let m = build(t, 100.0);
        let p = m.forecast_labels.last().unwrap();
        let (oi, rev) = (format!("OperatingIncome.{p}"), format!("Revenue.{p}"));
        let mut s = m.start.clone();
        m.model.set(&mut s, &[(m.keys.margin_shift, 0.01)]);
        assert!(close(v(&m, &s, &oi) - v(&m, &m.start, &oi), 0.01 * v(&m, &s, &rev), 1e-6), "{t}");
    }
}

/// Caterpillar's quarterly report gives debt only by segment. Missing is not zero.
#[test]
fn quarter_without_debt_falls_back_to_the_annual_balance_sheet() {
    let m = build("CAT", 580.0);
    let g = |k: &str| v(&m, &m.start, k);
    let y = &m.last_actual;
    assert!(close(g("Debt"), g(&format!("ShortDebt.{y}")) + g(&format!("LongDebt.{y}")), 0.1), "{}", g("Debt"));
    assert!(g("InterestCoverage") < 20.0, "{}", g("InterestCoverage"));
    assert!(m.warnings.iter().any(|w| w.contains("annual balance sheet")), "{:?}", m.warnings);
    for t in INDUSTRIAL.into_iter().filter(|t| *t != "F") {
        let m = build(t, 100.0);
        let y = &m.last_actual;
        let past: f64 = ["ShortDebt", "LongDebt"].iter().filter_map(|k| m.model.find(&format!("{k}.{y}"))).map(|c| m.model.get(&m.start, c)).sum();
        let now = v(&m, &m.start, "Debt");
        assert!(now > past * 0.5, "{t}: debt fell from {past} to {now}");
    }
}

/// With nine months reported, the first year's default margin is mostly what was reported.
#[test]
fn first_year_defaults_include_the_months_already_reported() {
    let m = build("KO", 90.0);
    let cols = &m.sheets[0].columns;
    let ytd = &cols[cols.len() - 2];
    let g = |k: &str, p: &str| v(&m, &m.start, &format!("{k}.{p}"));
    let p = &m.forecast_labels[0];
    let average = g("CostOfRevenueRate", &m.forecast_labels[1]);
    let first = g("CostOfRevenueRate", &m.forecast_labels[0]);
    let expect = (g("CostOfRevenue", p) - g("CostOfRevenue", ytd)) / g("OpenSales", p);
    assert_eq!(average, first);
    assert!((first - expect).abs() < 0.002, "{first} vs {expect}, {ytd}");
}

// --- Findings of the independent review ------------------------------------------------

fn split(date: &str, ratio: f64) -> tieout_data::market::Split {
    tieout_data::market::Split { date: date.parse().unwrap(), ratio }
}
fn with(c: &tieout_data::Company, m: &tieout_data::market::MarketInputs) -> CompanyModel {
    let s = tieout_data::Statements::from_company(c, 10).unwrap();
    CompanyModel::build(c, &s, m, &Options::default()).unwrap()
}

#[test]
fn split_after_the_last_report_restates_shares_and_history() {
    // Netflix split 10 for 1 on 17 November 2025, after its third-quarter report.
    let c = common::company("NFLX").as_of("2025-11-20".parse().unwrap());
    let mut mk = common::market(105.67);
    mk.quote.as_mut().unwrap().value.date = "2025-11-20".parse().unwrap();
    let before = with(&c, &mk);
    mk.splits = Some(tieout_data::market::Observed { value: vec![split("2025-11-17", 10.0)], source: "test".into(), as_of: None, stale: false });
    let after = with(&c, &mk);
    let (b, a) = (|k: &str| v(&before, &before.start, k), |k: &str| v(&after, &after.start, k));
    assert!(common::close(a("BasicShares"), 10.0 * b("BasicShares"), 1e-12));
    assert!(a("MarketCap") > 400e9 && a("MarketCap") < 500e9, "{}", a("MarketCap"));
    assert!(common::close(a("DilutedEps.FY22"), b("DilutedEps.FY22") / 10.0, 1e-12));
    assert!(common::close(a("DilutedShares.FY22"), b("DilutedShares.FY22") * 10.0, 1e-12));
    let cell = after.model.cell(after.model.find("DilutedEps.FY22").unwrap());
    assert!(cell.note.contains("10-for-1"), "{}", cell.note);
}

#[test]
fn share_history_has_no_breaks_once_splits_are_known() {
    for (t, date, ratio) in [("GOOGL", "2022-07-18", 20.0), ("AAPL", "2020-08-31", 4.0), ("WMT", "2024-02-26", 3.0), ("NFLX", "2025-11-17", 10.0)] {
        let c = common::company(t);
        let s = tieout_data::Statements::from_company(&c, 10).unwrap().restated(&[split(date, ratio)]);
        let n: Vec<f64> = s.annual().filter_map(|c| s.value(tieout_data::Line::DilutedShares, c)?.try_into().ok()).collect();
        assert!(n.len() >= 4 && n.windows(2).all(|w| (w[1] / w[0] - 1.0).abs() < 0.12), "{t} {n:?}");
        // Restating twice changes nothing more.
        let again = s.clone().restated(&[split(date, ratio)]);
        assert_eq!(s.value(tieout_data::Line::DilutedShares, s.annual().next().unwrap()), again.value(tieout_data::Line::DilutedShares, again.annual().next().unwrap()));
    }
}

#[test]
fn rising_depreciation_lowers_operating_income() {
    let m = common::build("GOOGL", 200.0);
    let last = m.forecast_labels.last().unwrap().clone();
    let k = |key: &str| format!("{key}.{last}");
    let income = v(&m, &m.start, &k("OperatingIncome"));
    let mut s = m.start.clone();
    let edits: Vec<_> = m.forecast_labels.iter().filter_map(|p| m.model.find(&format!("CapexRate.{p}"))).map(|c| (c, m.model.get(&s, c) + 0.05)).collect();
    m.model.set(&mut s, &edits);
    let more = v(&m, &s, &k("Depreciation")) - v(&m, &m.start, &k("Depreciation"));
    assert!(more > 1e9);
    assert!(common::close(income - v(&m, &s, &k("OperatingIncome")), more, 1e-9), "extra depreciation has to be charged in full");
}

#[test]
fn interest_does_not_shelter_operating_income() {
    // The cost of capital already counts the tax saved by interest.
    let m = common::build("KO", 93.59);
    let mut s = m.start.clone();
    m.model.set(&mut s, &[(m.model.find("DebtRate.FY27E").unwrap(), 0.6)]);
    assert!(v(&m, &s, "LossesBroughtForward.FY28E") > 0.0, "the case has to create a loss");
    assert!(m.model.get(&s, m.keys.value) <= m.model.get(&m.start, m.keys.value) + 1e-9);
    let f = common::build("F", 12.59);
    for p in &f.forecast_labels {
        let (tax, oi) = (v(&f, &f.start, &format!("OperatingTax.{p}")), v(&f, &f.start, &format!("OperatingIncome.{p}")));
        assert!(tax >= 0.0 && (oi <= 0.0 || tax > 0.0), "{p}: {tax} on {oi}");
    }
}

#[test]
fn affiliates_inside_operating_income_are_not_added_again() {
    let m = common::build("XOM", 110.0);
    assert!(!has(&m, "BridgeLong"), "their profit is already in operating income");
    assert_eq!(v(&m, &m.start, "OtherNonOperating.FY27E"), 0.0);
    assert!(m.warnings.iter().any(|w| w.contains("affiliates")), "{:?}", m.warnings);
    // Coca-Cola reports them apart, so there they count.
    let m = common::build("KO", 93.59);
    assert!(has(&m, "BridgeLong") && v(&m, &m.start, "OtherNonOperating.FY27E") > 0.0);
}

#[test]
fn lines_left_out_of_the_quarterly_report_carry_forward() {
    let m = common::build("COST", 900.0);
    assert!(v(&m, &m.start, "CarriedFinanceLeases") > 1.3e9);
    assert!(m.warnings.iter().any(|w| w.contains("inance leases") && w.contains("FY26")), "{:?}", m.warnings);
    assert!(v(&common::build("NUE", 274.0), &common::build("NUE", 274.0).start, "BridgeLong") > 4e8);
    // A quarterly report that drops only long-term debt.
    let full = common::build("KO", 93.59);
    let c = common::company_without("KO", &["LongTermDebtNoncurrent", "LongTermDebtAndCapitalLeaseObligations"], &full.balance.1.to_string());
    let cut = with(&c, &common::market(93.59));
    let (a, b) = (v(&full, &full.start, "Debt"), v(&cut, &cut.start, "Debt"));
    assert!(b > 0.7 * a, "{b} against {a}");
    assert!(cut.warnings.iter().any(|w| w.to_lowercase().contains("long-term debt")), "{:?}", cut.warnings);
}

#[test]
fn growth_for_ever_is_taxed_at_the_full_rate() {
    let m = common::build("PFE", 25.0);
    let last = m.forecast_labels.last().unwrap();
    let oi = v(&m, &m.start, &format!("OperatingIncome.{last}"));
    assert!(v(&m, &m.start, &format!("TaxRate.{last}")) < 0.10);
    assert!(common::close(v(&m, &m.start, "FinalProfit"), oi * 0.75, 1e-12));
    assert!(m.sheets.iter().any(|s| s.rows.iter().any(|r| r.cells.first().copied().flatten() == m.model.find("TerminalTax"))), "it has to be visible");
}

#[test]
fn pension_deficits_are_mentioned() {
    for t in ["DAL", "XOM"] {
        assert!(common::build(t, 80.0).warnings.iter().any(|w| w.contains("pension")), "{t}");
    }
}

#[test]
fn every_assumption_is_on_a_screen() {
    for t in common::INDUSTRIAL {
        let m = common::build(t, 100.0);
        let shown: std::collections::HashSet<_> = m.sheets.iter().flat_map(|s| &s.rows).flat_map(|r| r.cells.iter().flatten().copied()).collect();
        let hidden: Vec<_> = m.model.ids().filter(|&c| m.model.cell(c).kind == tieout_engine::Kind::Input && !shown.contains(&c)).map(|c| m.model.cell(c).key.clone()).collect();
        assert!(hidden.is_empty(), "{t}: {hidden:?}");
    }
}

/// Companies change how they split their costs. The forecast must carry all of them,
/// whichever lines the latest report happens to show.
#[test]
fn costs_that_the_latest_report_splits_differently_stay_in_the_forecast() {
    let margin = |c: &tieout_data::Company| {
        let s = tieout_data::Statements::from_company(c, 10).unwrap();
        let m = CompanyModel::build(c, &s, &common::market(100.0), &Options::default()).unwrap();
        let get = |k: &str| m.model.get(&m.start, m.model.find(k).unwrap_or_else(|| panic!("no {k}")));
        let year = &m.forecast_labels[1];
        get(&format!("OperatingIncome.{year}")) / get(&format!("Revenue.{year}"))
    };
    let whole = margin(&common::company("KO"));
    assert!(whole > 0.2 && whole < 0.4, "{whole}");
    // The latest year no longer gives the cost of revenue.
    let c = common::company_without("KO", &["CostOfGoodsAndServicesSold", "CostOfRevenue", "CostOfGoodsSold", "GrossProfit"], "2025-12-31");
    let x = margin(&c);
    assert!((x - whole).abs() < 0.02, "{x} against {whole}");
    // The latest year no longer gives operating income.
    let c = common::company_without("KO", &["OperatingIncomeLoss"], "2025-12-31");
    let x = margin(&c);
    assert!((x - whole).abs() < 0.04, "{x} against {whole}");
}

#[test]
fn a_company_that_never_gives_its_operating_costs_has_no_value_until_they_are_typed() {
    let pretax = "IncomeLossFromContinuingOperationsBeforeIncomeTaxes";
    let tags = ["ExtraordinaryItemsNoncontrollingInterest", "MinorityInterestAndIncomeLossFromEquityMethodInvestments", "DomesticAndForeign"].map(|x| format!("{pretax}{x}"));
    let mut tags: Vec<&str> = tags.iter().map(String::as_str).collect();
    // Without the tax either, profit before it cannot be worked out.
    tags.extend(["OperatingIncomeLoss", "IncomeTaxExpenseBenefit", "CostsAndExpenses", "SellingGeneralAndAdministrativeExpense", "GeneralAndAdministrativeExpense"]);
    let c = common::company_without("KO", &tags, "*");
    let s = tieout_data::Statements::from_company(&c, 10).unwrap();
    let m = CompanyModel::build(&c, &s, &common::market(100.0), &Options::default()).unwrap();
    assert!(m.model.get(&m.start, m.keys.value).is_nan(), "costs nobody gave must not count as profit");
    let names: Vec<_> = m.missing(&m.start).iter().map(|&c| m.model.cell(c).key.clone()).collect();
    assert!(names.iter().any(|k| k.starts_with("OtherOperatingRate")), "{names:?}");
}

#[test]
fn interest_can_be_charged_on_opening_balances_instead_of_average_ones() {
    let m = common::build("KO", 93.59);
    let get = |s: &tieout_engine::State, k: &str| m.model.get(s, m.model.find(k).unwrap());
    let owed = |s: &tieout_engine::State, y: &str| ["ShortDebt", "LongDebt", "Revolver"].iter().map(|k| get(s, &format!("{k}.{y}"))).sum::<f64>();
    let mut s = m.start.clone();
    let rate = get(&s, "DebtRate.FY28E");
    assert!((get(&s, "InterestExpense.FY28E") / (rate * (owed(&s, "FY27E") + owed(&s, "FY28E")) / 2.0) - 1.0).abs() < 1e-12);
    m.model.set(&mut s, &[(m.model.find("AverageInterest").unwrap(), 0.0)]);
    assert!((get(&s, "InterestExpense.FY28E") / (rate * owed(&s, "FY27E")) - 1.0).abs() < 1e-12);
    assert!(get(&s, "BalanceCheck.FY28E").abs() < 5e6);
}

#[test]
fn ko_interim_case_shocks_land_only_on_the_remaining_quarter() {
    let m = build("KO", 93.59);
    let get = |s: &State, key: &str| v(&m, s, &format!("{key}.FY26E"));
    for c in m.cases(&m.start) {
        assert_eq!(get(&c.state, "ReportedSales"), 39_232e6);
        assert_eq!(get(&c.state, "ReportedEbit"), 13_496e6);
        assert_eq!(get(&c.state, "PriorOpenSales"), 11_822e6);
        assert_eq!(get(&c.state, "OperatingViolation"), 0.);
        assert!((get(&c.state, "FreeCashFlow") - get(&c.state, "FlowReported") - get(&c.state, "FlowAhead")).abs() < 0.01);
    }
    let mut s = m.start.clone();
    m.model.set(&mut s, &[(m.keys.growth_shift, 0.10)]);
    assert!((get(&s, "Revenue") - get(&m.start, "Revenue") - 1182.2e6).abs() < 0.01);
    m.model.set(&mut s, &[(m.keys.growth_shift, 0.), (m.keys.margin_shift, 0.1)]);
    assert!((get(&s, "OperatingIncome") - get(&m.start, "OperatingIncome") - get(&s, "OpenSales") * 0.1).abs() < 0.01);
    m.model.set(&mut s, &[(m.keys.margin_shift, 0.9)]);
    assert_eq!(get(&s, "OperatingViolation"), 1.);
    m.model.set(&mut s, &[(m.keys.growth_shift, -1.5)]);
    assert!(get(&s, "OperatingViolation") > 0.);
}

#[test]
fn exit_dilution_and_terminal_fade_are_independent() {
    let m = build("KO", 93.59);
    let mut s = m.start.clone();
    assert!(v(&m, &s, "ExitDilutedCount") > v(&m, &s, "DilutedCount"));
    let x = v(&m, &s, "ExitValue");
    m.model.set(&mut s, &[(m.keys.terminal_growth, v(&m, &m.start, "Wacc"))]);
    assert!(v(&m, &s, "ValuePerShare").is_nan());
    assert!(v(&m, &s, "ExitValue").is_finite() && x.is_finite());
    m.model.set(&mut s, &[(m.model.find("ReturnFade").unwrap(), 1.), (m.model.find("TerminalTax").unwrap(), 1.2)]);
    assert_eq!(v(&m, &s, "TerminalReturn"), v(&m, &s, "Wacc"));
    assert_eq!(v(&m, &s, "TerminalTaxError"), 1.);
}

#[test]
fn full_model_gradients_agree_with_central_differences() {
    for t in ["KO", "MSFT", "JPM"] {
        let m = build(t, 93.59);
        let grad = m.model.checked_gradient(&m.start, m.keys.value).expect("converged adjoint");
        for id in [m.keys.growth_shift, m.keys.margin_shift, m.keys.wacc_shift] {
            let price = |step| {
                let mut s = m.start.clone();
                m.model.set(&mut s, &[(id, m.model.get(&m.start, id) + step)]);
                m.model.get(&s, m.keys.value)
            };
            let numerical = (price(1e-6) - price(-1e-6)) / 2e-6;
            assert!(close(grad[id.index()], numerical, 1e-5), "{t} {} {} vs {numerical}", m.model.cell(id).key, grad[id.index()]);
        }
    }
}
