mod common;
use chrono::NaiveDate;
use common::*;
use tieout_engine::State;
use tieout_models::{CompanyModel, Figures, Options, Party, SheetId, Year};

fn v(m: &CompanyModel, s: &State, key: &str) -> f64 {
    m.model.get(s, m.model.find(key).unwrap_or_else(|| panic!("no cell {key}")))
}
fn at(m: &CompanyModel, key: &str) -> f64 {
    v(m, &m.start, key)
}
fn day(s: &str) -> NaiveDate {
    s.parse().unwrap()
}

// --- Another company, in brief ------------------------------------------------------

#[test]
fn a_party_repeats_what_the_full_model_says() {
    for t in ["KO", "MSFT", "DAL", "NUE"] {
        let m = build(t, 100.0);
        let p = Party::from_model(&m);
        assert_eq!((p.ticker.as_str(), p.price), (t, Some(100.0)));
        let cap = p.price.unwrap() * p.basic.unwrap();
        assert!(close(cap, at(&m, "MarketCap"), 1e-12));
        assert!(close(cap + p.claims.unwrap(), at(&m, "MarketEnterprise"), 1e-12), "{t}");
        assert!(close(p.ltm.ebitda.unwrap(), at(&m, "Ebitda.LTM"), 1e-12));
        assert!(close(p.ltm.net_income.unwrap(), at(&m, "NetIncome.LTM"), 1e-12));
        assert_eq!(p.years.iter().filter(|y| y.actual).count(), 3);
        for y in &p.years {
            assert!(close(y.f.revenue.unwrap(), at(&m, &format!("Revenue.{}", y.label)), 1e-12), "{t} {}", y.label);
        }
        let last = p.years.iter().rfind(|y| y.actual).unwrap();
        assert_eq!((&last.label, last.end), (&m.last_actual, m.year_end));
        let again: Party = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!((again.options, again.balance_date, again.years.len()), (p.options, p.balance_date, p.years.len()));
        assert!(close(again.years[4].f.revenue.unwrap(), p.years[4].f.revenue.unwrap(), 1e-15));
    }
}

#[test]
fn years_are_restated_to_another_year_end_and_never_extrapolated() {
    let p = Party::from_model(&build("MSFT", 100.0));
    let year = |l: &str| p.years.iter().find(|y| y.label == l).unwrap();
    let (a, b) = (year("FY26"), year("FY27E"));
    assert_eq!(a.end, day("2026-06-30"));
    let mix = p.share_of_years(day("2026-12-31")).unwrap();
    assert_eq!((p.years[mix.0].label.as_str(), p.years[mix.1].label.as_str()), ("FY26", "FY27E"));
    assert!(close(mix.2, 184.0 / 365.0, 1e-12), "{}", mix.2);
    let revenue = p.in_year_to(day("2026-12-31"), |f| f.revenue).unwrap();
    let want = a.f.revenue.unwrap() * 181.0 / 365.0 + b.f.revenue.unwrap() * 184.0 / 365.0;
    assert!(close(revenue, want, 1e-12));
    // A year that ends a few days away is the same year.
    assert_eq!(p.in_year_to(day("2026-07-04"), |f| f.revenue), a.f.revenue);
    for far in ["2020-12-31", "2045-12-31"] {
        assert_eq!(p.in_year_to(day(far), |f| f.revenue), None, "{far}");
    }
}

#[test]
fn a_company_that_files_no_total_share_count_is_counted_by_its_average() {
    let c = company_without_count("KO");
    let s = tieout_data::Statements::from_company(&c, 10).unwrap();
    let n = s.shares_outstanding().expect("the diluted average stands in");
    assert!(format!("{:?}", n.how).contains("diluted average"));
    let p = Party::from_model(&CompanyModel::build(&c, &s, &market(90.0), &Options::default()).unwrap());
    assert!(p.basic.is_some_and(|x| x > 4.0e9 && x < 4.6e9), "{:?}", p.basic);
}

// --- Trading comparables --------------------------------------------------------------

/// A made-up company with a market value of 1,000 and enterprise value as given.
/// Its years end in December and its figures grow by `growth` from FY26 to FY27.
fn made_up(ticker: &str, ev: f64, ebitda: f64, income: f64, growth: f64) -> Party {
    let f = |x: f64| Figures { revenue: Some(500.0 * x), ebitda: Some(ebitda * x), ebit: Some(0.8 * ebitda * x), net_income: Some(income * x) };
    let year = |y: i32, x: f64| Year { label: format!("FY{y}"), end: NaiveDate::from_ymd_opt(2000 + y, 12, 31).unwrap(), actual: y < 26, f: f(x) };
    Party {
        ticker: ticker.into(),
        name: format!("{ticker} Corp"),
        price: Some(10.0),
        price_date: day("2026-12-23"),
        basic: Some(100.0),
        unvested: None,
        options: None,
        claims: Some(ev - 1000.0),
        debt: Some(300.0),
        cash: Some(100.0),
        assets: Some(2000.0),
        goodwill: Some(200.0),
        book_equity: Some(700.0),
        balance_date: day("2026-09-30"),
        ltm: f(1.0),
        years: vec![year(25, 1.0), year(26, 1.0), year(27, 1.0 + growth), year(28, 1.0 + growth), year(29, 1.0 + growth), year(30, 1.0 + growth)],
        saved: false,
        filings: vec![],
    }
}
fn trio() -> Vec<Party> {
    vec![made_up("AAA", 1200.0, 150.0, 80.0, 0.02), made_up("BBB", 1000.0, 100.0, 50.0, 0.05), made_up("CCC", 1500.0, 100.0, -20.0, 0.12)]
}
fn with(t: &str, price: f64, peers: Vec<Party>, target: Option<Party>) -> CompanyModel {
    build_with(t, price, &Options { peers, target, ..Default::default() })
}

#[test]
fn comparables_match_figures_worked_by_hand() {
    let m = with("KO", 90.0, trio(), None);
    let g = |k: &str| at(&m, k);
    // EV ÷ EBITDA of 8, 10 and 15.
    assert_eq!(["AAA", "BBB", "CCC"].map(|t| g(&format!("PeerEvEbitda.{t}"))), [8.0, 10.0, 15.0]);
    assert_eq!(["Low", "Lower", "Median", "Upper", "High"].map(|q| g(&format!("Stat{q}.EvEbitda"))), [8.0, 9.0, 10.0, 12.5, 15.0]);
    assert!(close(g("StatMean.EvEbitda"), 11.0, 1e-12));
    // A loss has no price to earnings, and does not count as a low one.
    assert!(g("PeerPe.CCC").is_nan());
    assert_eq!((g("StatLow.Pe"), g("StatMedian.Pe"), g("StatHigh.Pe")), (12.5, 16.25, 20.0));
    let claims = g("MarketEnterprise") - g("MarketCap");
    let want = (10.0 * g("Ebitda.LTM") - claims) / g("BasicShares");
    assert!(close(g("CompsMid.EvEbitda"), want, 1e-12));
    assert!(close(g("CompsHigh.Pe"), g("StatUpper.Pe") * g("NetIncome.LTM") / g("BasicShares"), 1e-12));
    // The year ahead: the company's own next full year, FY27.
    assert!(close(g("PeerEvEbitdaAhead.CCC"), 15.0 / 1.12, 1e-12));
    assert!(close(g("PeerGrowth.CCC"), 0.12, 1e-12));
    assert!(close(g("OwnEvEbitdaAhead"), g("MarketEnterprise") / g("Ebitda.FY27E"), 1e-12));
}

#[test]
fn a_company_valued_at_its_own_multiple_is_worth_its_price() {
    let m = build("HD", 330.0);
    let own = Party::from_model(&m);
    let m = with("HD", 330.0, vec![Party { ticker: "TWIN".into(), ..own }], None);
    for k in ["EvRevenue", "EvEbitda", "EvEbit", "Pe", "EvRevenueAhead", "EvEbitdaAhead", "EvEbitAhead", "PeAhead"] {
        assert!(close(at(&m, &format!("CompsMid.{k}")), 330.0, 1e-9), "{k}: {}", at(&m, &format!("CompsMid.{k}")));
    }
}

#[test]
fn growth_regression_is_least_squares() {
    let mut peers = trio();
    peers.push(made_up("DDD", 1300.0, 90.0, 40.0, 0.08));
    // Nothing usable: its EBITDA is negative.
    peers.push(made_up("EEE", 900.0, -10.0, -40.0, 0.30));
    let m = with("KO", 90.0, peers, None);
    let pts = [(0.02, 8.0 / 1.02), (0.05, 10.0 / 1.05), (0.12, 15.0 / 1.12), (0.08, 1300.0 / 90.0 / 1.08)];
    let n = pts.len() as f64;
    let (sx, sy) = (pts.iter().map(|p| p.0).sum::<f64>(), pts.iter().map(|p| p.1).sum::<f64>());
    let (sxx, sxy) = (pts.iter().map(|p| p.0 * p.0).sum::<f64>(), pts.iter().map(|p| p.0 * p.1).sum::<f64>());
    let slope = (n * sxy - sx * sy) / (n * sxx - sx * sx);
    let start = (sy - slope * sx) / n;
    assert!(close(at(&m, "FitSlope"), slope, 1e-9) && close(at(&m, "FitIntercept"), start, 1e-9));
    assert!(close(at(&m, "FitMultiple"), start + slope * at(&m, "OwnGrowth"), 1e-9));
    let r2 = at(&m, "FitR2");
    assert!(r2 > 0.0 && r2 <= 1.0, "{r2}");
    // Two points always lie on a line, so they prove nothing.
    let m = with("KO", 90.0, trio()[..2].to_vec(), None);
    assert!(at(&m, "FitSlope").is_nan() && at(&m, "FitValue").is_nan());
}

#[test]
fn no_peers_is_not_an_error() {
    let m = build("KO", 90.0);
    let s = m.sheets.iter().find(|s| s.id == SheetId::Peers).unwrap();
    assert!(s.rows.iter().any(|r| r.label.starts_with("KO")));
    assert!(m.model.find("StatMedian.EvEbitda").is_none());
    assert!(m.missing(&m.start).is_empty());
}

// --- Buyout ------------------------------------------------------------------------------

/// The state with debt filled in where filings do not give it.
fn funded(m: &CompanyModel) -> State {
    let mut s = m.start.clone();
    if v(m, &s, "Debt").is_nan() {
        m.model.set(&mut s, &[(m.model.find("Debt").unwrap(), 150e9)]);
    }
    s
}
fn set(m: &CompanyModel, s: &State, edits: &[(&str, f64)]) -> State {
    let mut s = s.clone();
    let e: Vec<_> = edits.iter().map(|&(k, x)| (m.model.find(k).unwrap_or_else(|| panic!("no cell {k}")), x)).collect();
    m.model.set(&mut s, &e);
    s
}
fn buyout_columns(m: &CompanyModel) -> Vec<String> {
    m.sheets.iter().find(|s| s.id == SheetId::Buyout).unwrap().columns.clone()
}

fn check_buyout(m: &CompanyModel, s: &State, what: &str) {
    let g = |k: &str| v(m, s, k);
    assert!(close(g("SourcesTotal"), g("UsesTotal"), 1e-12), "{what}: sources {} uses {}", g("SourcesTotal"), g("UsesTotal"));
    let columns = buyout_columns(m);
    for (i, p) in columns.iter().enumerate() {
        let y = |k: &str| g(&format!("{k}.{p}"));
        let scale = y("BuyoutDebt").abs() + g("OfferEquity").abs();
        assert!(y("BuyoutCheck").abs() <= 1e-9 * scale, "{what} {p}: out of balance by {}", y("BuyoutCheck"));
        for k in ["TermLoan", "BuyoutRevolver", "PikNotes"] {
            assert!(y(k) >= -1e-6 * scale, "{what} {p}: {k} is {}", y(k));
        }
        if i > 0 {
            let before = |k: &str| g(&format!("{k}.{}", columns[i - 1]));
            assert!(y("BuyoutRevolver") <= g("RevolverLimit") + 1e-6);
            assert!(close(y("FundingGap"), (g("MinimumCash") - y("BuyoutCash")).max(0.), 1e-5) || y("FundingGap").abs() < 1e-5);
            assert!(y("BuyoutCash") + y("FundingGap") >= g("MinimumCash") - 1e-9 * scale, "{what} {p}: cash {} below the minimum", y("BuyoutCash"));
            let roll = before("BuyoutCash") + y("BuyoutFlow") + (y("BuyoutRevolver") - before("BuyoutRevolver")) + (y("TermLoan") - before("TermLoan"));
            assert!((roll - y("BuyoutCash")).abs() <= 1e-9 * scale, "{what} {p}: cash does not roll");
        }
    }
    let parts: f64 = ["FromGrowth", "FromMultiple", "FromDebt", "FromFees", "FromOutside"].iter().map(|k| g(k)).sum();
    assert!((parts - g("BuyoutGain")).abs() <= 1e-9 * g("OfferEquity"), "{what}: parts {parts}, gain {}", g("BuyoutGain"));
}

#[test]
fn every_buyout_balances_and_its_parts_add_up() {
    for t in INDUSTRIAL {
        let m = build(t, 100.0);
        let s = funded(&m);
        assert!(m.model.loop_errors(&s).is_empty(), "{t}: {:?}", m.model.loop_errors(&s));
        assert_eq!(buyout_columns(&m).len(), 6, "{t}: closing and five years");
        check_buyout(&m, &s, t);
    }
}

#[test]
fn buyout_identities_survive_random_edits() {
    for t in ["KO", "DAL", "NUE", "NFLX"] {
        let m = build(t, 80.0);
        let names = ["OfferPremium", "TermTurns", "NoteTurns", "PikTurns", "Sweep", "GrowthShift", "MarginShift", "TermSpread", "Amortize", "DebtFee", "ExitShift", "CoverageCovenant"];
        let mut s = m.start.clone();
        let mut x = 2463534242u64;
        for round in 0..60 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            let k = names[(x % names.len() as u64) as usize];
            let size = if k.ends_with("Turns") || k == "ExitShift" { 2.0 } else { 0.1 };
            let to = m.model.get(&m.start, m.model.find(k).unwrap()) + size * (((x >> 32) % 200) as f64 / 100.0 - 1.0);
            let to = if k == "GrowthShift" || k == "MarginShift" || k == "ExitShift" { to } else { to.max(0.0) };
            s = set(&m, &s, &[(k, if k == "Sweep" { to.min(1.0) } else { to })]);
            if m.model.loop_errors(&s).is_empty() {
                check_buyout(&m, &s, &format!("{t} edit {round} of {k}"));
            }
        }
    }
}

#[test]
fn paying_the_highest_price_gives_exactly_the_target_return() {
    for t in INDUSTRIAL {
        let m = build(t, 100.0);
        let s = funded(&m);
        for (key, target) in [("MaxPrice", 0.20), ("MaxPriceLow", 0.25), ("MaxPriceHigh", 0.15)] {
            let p = v(&m, &s, key);
            if p.is_nan() {
                // Either a sale leaves nothing, or even shares that cost next to nothing return too little.
                let end = v(&m, &s, &format!("ExitEquity.{}", buyout_columns(&m).last().unwrap()));
                let free = set(&m, &s, &[("OfferPremium", -0.9999)]);
                assert!(v(&m, &s, "FundingShortfall") > 0. || end <= 0.0 || v(&m, &free, "SponsorIrr") < target, "{t} {key}: there is a price that would do");
                continue;
            }
            assert!(p > 0.0, "{t} {key}: {p}");
            let at = set(&m, &s, &[("OfferPremium", p / 100.0 - 1.0)]);
            if v(&m, &at, "SponsorEquity") <= 0.0 {
                continue;
            }
            assert!(close(v(&m, &at, "SponsorIrr"), target, 1e-7), "{t} {key}: {} at {p}", v(&m, &at, "SponsorIrr"));
        }
        // Paying more never earns more.
        let up = set(&m, &s, &[("OfferPremium", 0.40)]);
        let (more, less) = (v(&m, &up, "SponsorIrr"), v(&m, &s, "SponsorIrr"));
        // A sponsor already wiped out cannot lose more than everything.
        assert!(more < less || less == -1.0 || less.is_nan(), "{t}: {more} against {less}");
    }
}

/// Without debt or fees the return is that of the bare cash flows, which can be
/// checked without any of the debt machinery.
#[test]
fn fees_are_written_off_in_full_even_over_part_of_a_year_or_none() {
    let m = common::build("KO", 93.59);
    let get = |s: &State, k: &str| m.model.get(s, m.model.find(k).unwrap());
    let years = buyout_columns(&m);
    for (over, first) in [(7.0, 1.0 / 7.0), (2.5, 1.0 / 2.5), (0.0, 1.0)] {
        let mut s = m.start.clone();
        m.model.set(&mut s, &[(m.model.find("FeeYears").unwrap(), over)]);
        let fees = get(&s, "FinancingFees");
        let off: Vec<f64> = years.iter().filter_map(|y| m.model.find(&format!("FeesWrittenOff.{y}"))).map(|c| m.model.get(&s, c)).collect();
        assert!((off[0] / fees - first).abs() < 1e-12, "{over}: {off:?}");
        assert!(over > 5.0 || (off.iter().sum::<f64>() / fees - 1.0).abs() < 1e-12, "{over}: {off:?}");
    }
}

#[test]
fn a_buyout_without_debt_earns_the_bare_cash_flows() {
    let m = build("HD", 330.0);
    let edits = vec![("TermTurns", 0.0), ("NoteTurns", 0.0), ("PikTurns", 0.0), ("RevolverTurns", 0.0), ("AdviceFee", 0.0)];
    let mut s = set(&m, &m.start, &edits);
    for p in &m.forecast_labels {
        s = set(&m, &s, &[(&format!("CashYield.{p}"), 0.0)]);
    }
    let columns = buyout_columns(&m);
    let g = |k: &str| v(&m, &s, k);
    let mut cash = g("MinimumCash");
    for p in &columns[1..] {
        let y = |k: &str| g(&format!("{k}.{p}"));
        let ebit = y("BuyoutEbitda") - y("BuyoutDepreciation");
        let rate = m.model.find(&format!("TaxRate.{p}")).map_or_else(|| g(&format!("TaxRate.{}", m.forecast_labels.last().unwrap())), |c| m.model.get(&s, c));
        cash += y("BuyoutEbitda") - rate * (ebit + y("BuyoutOther")).max(0.0) + y("BuyoutOther") + y("BuyoutCapex") + y("BuyoutWorking") - y("BuyoutPaidOut");
    }
    let ebitda = g(&format!("BuyoutEbitda.{}", columns[5]));
    let equity = g("ExitMultiple") * ebitda * (1.0 - g("OutsideFraction")) + cash + g("KeptAssets");
    let want = (equity / g("SponsorEquity")).powf(0.2) - 1.0;
    assert!(close(g("SponsorIrr"), want, 1e-9), "{} vs {want}", g("SponsorIrr"));
}

#[test]
fn interest_above_the_limit_is_carried_forward_and_used_later() {
    let m = build("HD", 330.0);
    let s = set(&m, &m.start, &[("TermTurns", 3.0), ("NoteTurns", 1.0), ("GrowthShift", 0.05)]);
    let columns = buyout_columns(&m);
    let y = |s: &State, k: &str, i: usize| v(&m, s, &format!("{k}.{}", columns[i]));
    let mut carried = 0.0;
    for i in 1..columns.len() {
        // Within a dollar: the last of it is a small difference of large sums.
        assert!((y(&s, "InterestCarried", i) - carried).abs() < 1.0);
        let due = y(&s, "BuyoutInterest", i) + y(&s, "PikInterest", i);
        let limit = 0.3 * y(&s, "BuyoutEbitda", i) + y(&s, "BuyoutEarned", i);
        let allowed = y(&s, "InterestAllowed", i);
        assert!(close(allowed, (carried + due).min(limit), 1e-9));
        carried += due - allowed;
    }
    assert!(y(&s, "InterestCarried", 2) > 0.0, "the first year is above the limit");
    assert!((1..5).any(|i| y(&s, "InterestAllowed", i) > y(&s, "BuyoutInterest", i) + y(&s, "PikInterest", i)), "none was ever used");
}

#[test]
fn too_much_debt_gives_no_return_and_a_weak_year_draws_the_revolver() {
    let m = build("DAL", 60.0);
    let s = set(&m, &m.start, &[("TermTurns", 20.0)]);
    assert!(v(&m, &s, "SponsorEquity") <= 0.0);
    assert!(v(&m, &s, "SponsorIrr").is_nan());
    let s = set(&m, &m.start, &[("GrowthRate.FY27E", -0.45)]);
    let columns = buyout_columns(&m);
    assert!(columns[1..].iter().any(|p| v(&m, &s, &format!("BuyoutRevolver.{p}")) > 0.0));
    assert!(columns[1..].iter().any(|p| v(&m, &s, &format!("LeverageRoom.{p}")) < 0.0));
}

// --- Merger --------------------------------------------------------------------------------

/// A target with an enterprise value and earnings that make its price to earnings `pe`.
fn target(pe: f64) -> Party {
    let mut p = made_up("TGT", 1200.0, 150.0, 1000.0 / pe, 0.0);
    let scale = 1e7;
    for f in std::iter::once(&mut p.ltm).chain(p.years.iter_mut().map(|y| &mut y.f)) {
        for x in [&mut f.revenue, &mut f.ebitda, &mut f.ebit, &mut f.net_income] {
            *x = x.map(|x| x * scale);
        }
    }
    for x in [&mut p.basic, &mut p.claims, &mut p.debt, &mut p.cash, &mut p.assets, &mut p.goodwill, &mut p.book_equity] {
        *x = x.map(|x| x * scale);
    }
    p
}
fn merger_years(m: &CompanyModel) -> Vec<String> {
    m.sheets.iter().find(|s| s.id == SheetId::Merger).unwrap().columns.clone()
}
const BARE: [(&str, f64); 6] = [("DealPremium", 0.0), ("StockShare", 1.0), ("DealFee", 0.0), ("WriteUp", 0.0), ("Synergies", 0.0), ("CashUsed", 0.0)];

#[test]
fn a_bare_exchange_of_shares_adds_the_two_companies_together() {
    let m = with("KO", 90.0, vec![], Some(target(20.0)));
    let s = set(&m, &m.start, &BARE);
    let g = |k: &str| v(&m, &s, k);
    assert!(close(g("DealEquity"), 1e10, 1e-12));
    assert!(close(g("NewShares"), 1e10 / 90.0, 1e-12) && close(g("ExchangeRatio"), 10.0 / 90.0, 1e-12));
    let own = 90.0 * g("BuyerShares");
    assert!(close(g("HoldersShare"), own / (own + 1e10), 1e-12));
    for p in merger_years(&m) {
        let sum = g(&format!("NetIncome.{p}")) + 1e10 / 20.0;
        assert!(close(g(&format!("PfNetIncome.{p}")), sum, 1e-12), "{p}");
        assert!(close(g(&format!("PfEps.{p}")), sum / (g("BuyerShares") + g("NewShares")), 1e-12));
    }
}

#[test]
fn a_cheaper_target_paid_in_stock_adds_to_earnings_per_share_and_a_dearer_one_takes_away() {
    let own = build("KO", 90.0);
    let year = with("KO", 90.0, vec![], Some(target(20.0)));
    let first = merger_years(&year)[0].clone();
    let own_pe = 90.0 * at(&year, "BuyerShares") / at(&own, &format!("NetIncome.{first}"));
    for (pe, up) in [(0.6 * own_pe, true), (1.6 * own_pe, false)] {
        let m = with("KO", 90.0, vec![], Some(target(pe)));
        let s = set(&m, &m.start, &BARE);
        let a = v(&m, &s, &format!("Accretion.{first}"));
        assert_eq!(a > 0.0, up, "{pe} against {own_pe}: {a}");
    }
}

#[test]
fn a_cash_deal_costs_the_interest_and_the_write_off_worked_by_hand() {
    let m = with("KO", 90.0, vec![], Some(target(20.0)));
    let s = set(&m, &m.start, &[("StockShare", 0.0), ("CashUsed", 2e9), ("Synergies", 3e8)]);
    let g = |k: &str| v(&m, &s, k);
    let years = merger_years(&m);
    let price = 1.3e10;
    let debt = price * 1.01 - 2e9;
    assert!(close(g("MergerDebt"), debt, 1e-12) && g("NewShares") == 0.0);
    let write_up = 0.25 * (price - (7e9 - 2e9));
    assert!(close(g("WriteUpAmount"), write_up, 1e-12));
    let t = g("MarginalTax");
    assert!(close(g("MergerGoodwill"), price - 5e9 - write_up * (1.0 - t), 1e-12));
    for (i, p) in years.iter().enumerate() {
        let phase = [1.0 / 3.0, 2.0 / 3.0, 1.0, 1.0, 1.0][i];
        let before = 3e8 * phase - if i == 0 { 3e8 } else { 0.0 } - debt * g("CostOfDebt") - 2e9 * g(&format!("CashYield.{p}")) - write_up / 15.0;
        let want = g(&format!("NetIncome.{p}")) + 5e8 + before * (1.0 - t);
        assert!(close(g(&format!("PfNetIncome.{p}")), want, 1e-11), "{p}");
        let cash = (want + write_up / 15.0 * (1.0 - t)) / g("BuyerShares") / (g(&format!("NetIncome.{p}")) / g("BuyerShares")) - 1.0;
        assert!(close(g(&format!("CashAccretion.{p}")), cash, 1e-9));
    }
}

#[test]
fn synergies_that_break_even_do() {
    let m = with("MSFT", 480.0, vec![], Some(target(45.0)));
    for p in &merger_years(&m)[1..] {
        let need = at(&m, &format!("BreakEven.{p}"));
        let s = set(&m, &m.start, &[("Synergies", need)]);
        assert!(v(&m, &s, &format!("Accretion.{p}")).abs() < 1e-12, "{p}");
    }
    // In the first year the cost of integrating exceeds what is saved.
    assert!(at(&m, &format!("BreakEven.{}", merger_years(&m)[0])).is_nan());
}

#[test]
fn the_combined_balance_sheet_always_balances() {
    for t in INDUSTRIAL {
        for (who, other) in [("made up", target(20.0)), ("real", Party::from_model(&build(if t == "NUE" { "UNP" } else { "NUE" }, 100.0)))] {
            let m = with(t, 100.0, vec![], Some(other));
            let mut s = funded(&m);
            let names = ["DealPremium", "StockShare", "CashUsed", "WriteUp", "DealFee", "Synergies"];
            let mut x = 88172645463325252u64;
            for round in 0..25 {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                let k = names[(x % 6) as usize];
                let to = ((x >> 32) % 100) as f64 / 100.0 * if k == "CashUsed" || k == "Synergies" { 3e9 } else { 1.0 };
                s = set(&m, &s, &[(k, to)]);
                let (off, all) = (v(&m, &s, "PfCheck"), v(&m, &s, "PfAssets"));
                assert!(off.abs() <= 1e-12 * all, "{t}, {who}, edit {round} of {k}: {off} of {all}");
                assert!(v(&m, &s, "MergerDebt") >= 0.0);
            }
        }
    }
}

#[test]
fn a_target_with_a_loss_and_negative_equity_still_gives_an_answer() {
    let mut p = target(20.0);
    p.book_equity = Some(-3e9);
    p.goodwill = None;
    for y in &mut p.years {
        y.f.net_income = Some(-4e8);
    }
    let m = with("KO", 90.0, vec![], Some(p));
    let first = &merger_years(&m)[0];
    assert!(at(&m, &format!("Accretion.{first}")) < 0.0);
    assert!(at(&m, "PfCheck").abs() < 1.0);
    // A figure the target does not give is asked for, not taken as nothing.
    let mut p = target(20.0);
    p.basic = None;
    let m = with("KO", 90.0, vec![], Some(p));
    assert!(at(&m, "DealEquity").is_nan());
    let names: Vec<_> = m.missing_for(&m.start, m.model.find("DealEquity").unwrap()).iter().map(|&c| m.model.cell(c).key.clone()).collect();
    assert_eq!(names, ["OtherShares.TGT"]);
}

// --- Range of values ------------------------------------------------------------------------

#[test]
fn the_range_collects_every_method_and_brackets_its_own_middle() {
    let m = with("KO", 93.59, trio(), None);
    let all = m.ranges(&m.start);
    let find = |s: &str| all.iter().find(|r| r.label.contains(s)).unwrap_or_else(|| panic!("no {s} in {:?}", all.iter().map(|r| &r.label).collect::<Vec<_>>()));
    for r in &all {
        assert!(r.low <= r.high, "{}: {} to {}", r.label, r.low, r.high);
        assert!(r.mid.is_nan() || (r.low <= r.mid && r.mid <= r.high), "{}: {} in {} to {}", r.label, r.mid, r.low, r.high);
    }
    let dcf = find("cash flow");
    assert!(close(dcf.mid, at(&m, "ValuePerShare"), 1e-15) && dcf.low < dcf.mid && dcf.mid < dcf.high);
    let grid = m.grid(&m.start, &[-0.005, 0.005], &[-0.005, 0.005]);
    assert_eq!((dcf.low, dcf.high), (grid[1][0], grid[0][1]));
    let year = find("Past year");
    assert_eq!((year.low, year.high), (0.8 * 93.59, 1.2 * 93.59));
    assert_eq!(find("Buyout").low, at(&m, "MaxPriceLow"));
    assert_eq!(find("LTM").mid, at(&m, "CompsMid.EvEbitda"));
    // One more turn of EBITDA at the end is worth the same as one less costs.
    let exit = find("sold");
    assert!(close(exit.high - exit.mid, exit.mid - exit.low, 1e-9));
    // Without peers their rows are left out.
    let alone = build("KO", 93.59);
    assert_eq!(alone.ranges(&alone.start).len(), all.len() - 4);
}

#[test]
fn a_company_without_recent_depreciation_still_has_a_range() {
    let tags = ["DepreciationDepletionAndAmortization", "DepreciationAmortizationAndAccretionNet", "DepreciationAndAmortization", "DepreciationAmortizationAndOther", "Depreciation"];
    let c = company_without("KO", &tags, "2026-10-02");
    let s = tieout_data::Statements::from_company(&c, 10).unwrap();
    let m = CompanyModel::build(&c, &s, &market(93.59), &Options { peers: trio(), ..Default::default() }).unwrap();
    assert!(m.model.find("Ebitda.LTM").is_none() && at(&m, "ValuePerShare").is_finite());
    let all = m.ranges(&m.start);
    let exit = all.iter().find(|r| r.label.contains("sold")).unwrap();
    assert!(exit.low.is_nan() && exit.high.is_nan());
}

#[test]
fn a_ruined_company_has_no_highest_price_and_its_ranges_are_in_order() {
    for (t, price, margin) in [("NUE", 274.0, -0.08), ("DAL", 83.6, -0.12)] {
        let m = with(t, price, trio(), None);
        let s = set(&m, &m.start, &[("MarginShift", margin)]);
        let end = buyout_columns(&m).pop().unwrap();
        assert!(v(&m, &s, &format!("ExitEquity.{end}")) < 0.0, "{t}");
        assert!(["MaxPrice", "MaxPriceLow", "MaxPriceHigh"].iter().all(|k| v(&m, &s, k).is_nan()), "{t}: nothing is worth paying for a loss");
        for r in m.ranges(&s) {
            assert!(r.low <= r.high || r.low.is_nan() || r.high.is_nan(), "{t} {}: {} to {}", r.label, r.low, r.high);
        }
    }
}

#[test]
fn a_buyer_spends_no_more_cash_than_it_has() {
    let m = with("KO", 93.59, vec![], Some(Party::from_model(&build("HD", 330.0))));
    let held = at(&m, "BridgeCash") + at(&m, "BridgeShort") - at(&m, "MinimumCash");
    let s = set(&m, &m.start, &[("CashUsed", 1e11)]);
    assert!(close(v(&m, &s, "CashPaid"), held, 1e-12) && v(&m, &s, "PfCash") >= -1.0);
    // The rest is borrowed instead.
    let paid = ["StockPaid", "CashPaid", "MergerDebt"].iter().map(|k| v(&m, &s, k)).sum::<f64>();
    assert!(close(paid, v(&m, &s, "DealEquity") + v(&m, &s, "DealFees"), 1e-12));
}

#[test]
fn figures_nobody_filed_have_a_row_to_type_them_in() {
    let mut p = Party::from_model(&build("HD", 330.0));
    (p.basic, p.claims) = (None, None);
    for (id, m) in [(SheetId::Merger, with("KO", 93.59, vec![], Some(p.clone()))), (SheetId::Peers, with("KO", 93.59, vec![p.clone()], None))] {
        let sheet = m.sheets.iter().find(|s| s.id == id).unwrap();
        for key in ["OtherShares.HD", "OtherClaims.HD"] {
            let c = m.model.find(key).unwrap();
            assert!(sheet.rows.iter().any(|r| r.cells == [Some(c)]), "{key} is not on the {} screen", sheet.title);
        }
    }
}

/// The buyout's tax, year by year, from the figures shown.
#[test]
fn a_loss_under_the_sponsor_shelters_at_most_four_fifths_of_later_profit() {
    let m = build("HD", 330.0);
    let columns = buyout_columns(&m);
    let s = set(&m, &m.start, &[(&format!("OtherNonOperating.{}", columns[1]), -5e10)]);
    let y = |k: &str, i: usize| v(&m, &s, &format!("{k}.{}", columns[i]));
    let (mut losses, mut capped) = (0.0, false);
    for i in 1..columns.len() - 1 {
        let taxable = y("BuyoutEbitda", i) - y("BuyoutDepreciation", i) + y("BuyoutEarned", i) + y("BuyoutOther", i) - v(&m, &s, "FinancingFees") / 7.0 - y("InterestAllowed", i);
        let used = f64::min(losses, 0.8 * taxable.max(0.0));
        capped |= used > 0.0 && used < losses;
        assert!((y("BuyoutTax", i) - y("TaxRate", i) * (taxable.max(0.0) - used)).abs() < 1.0, "{}", columns[i]);
        losses += (-taxable).max(0.0) - used;
    }
    assert!(capped, "the limit was never reached");
}

#[test]
fn the_return_on_a_deal_is_measured_on_everything_it_costs() {
    let t = Party::from_model(&build("HD", 330.0));
    let m = with("KO", 93.59, vec![], Some(t.clone()));
    let s = set(&m, &m.start, &[("Synergies", 1e9)]);
    let year = m.sheets.iter().find(|s| s.id == SheetId::Merger).unwrap().columns[0].clone();
    let g = |k: &str| v(&m, &s, k);
    let end = m.year_end + chrono::Months::new(24);
    let ebit = t.in_year_to(end, |f| f.ebit).unwrap();
    let cost = g("DealEquity") + t.claims.unwrap() + g("DealFees");
    let want = (ebit + 1e9 * (1.0 / 3.0 - 1.0)) * (1.0 - g("MarginalTax")) / cost;
    assert!(close(g(&format!("DealReturn.{year}")), want, 1e-9), "{} vs {want}", g(&format!("DealReturn.{year}")));
}

#[test]
fn liquidity_and_integration_checks_are_separate_from_accounting() {
    let m = with("KO", 93.59, vec![], Some(Party::from_model(&build("HD", 330.))));
    let s = set(&m, &m.start, &[("RevolverTurns", 0.), ("MarginShift", -0.5)]);
    assert!(v(&m, &s, "FundingShortfall") > 0.);
    assert!(v(&m, &s, "SponsorIrr").is_nan() && v(&m, &s, "MaxPrice").is_nan());
    for p in buyout_columns(&m) {
        assert_eq!(v(&m, &s, &format!("BuyoutRevolver.{p}")), 0.);
        assert!(v(&m, &s, &format!("BuyoutCheck.{p}")).abs() < 0.1);
    }
    assert_eq!(at(&m, "TimingError"), 0.);
    let s = set(&m, &m.start, &[("IntegrationTiming.FY27E", 0.5)]);
    assert_eq!(v(&m, &s, "TimingError"), -0.5);
    assert!(v(&m, &s, "PfCheck").abs() < 0.1);
}
