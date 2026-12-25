mod common;
use chrono::NaiveDate;
use common::*;
use tieout_engine::State;
use tieout_models::{CompanyModel, Figures, Options, Party, SheetId, SoFar, Year};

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
        let options = p.options.map_or(0.0, |(n, strike)| n * (1.0 - strike / 100.0).max(0.0));
        let cap = p.price.unwrap() * (p.basic.unwrap() + p.unvested.unwrap_or(0.0) + options);
        assert!(close(cap, at(&m, "MarketCap"), 1e-12));
        assert!(close(p.debt.unwrap() + p.preferred.unwrap() + p.outside.unwrap() - p.cash.unwrap(), p.claims.unwrap(), 1e-9), "{t}");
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
        preferred: Some(0.0),
        outside: Some(ev - 1200.0),
        beta: Some(1.0),
        so_far: None,
        debt: Some(300.0),
        cash: Some(100.0),
        assets: Some(2000.0),
        goodwill: Some(200.0),
        book_equity: Some(700.0),
        balance_date: day("2026-09-30"),
        ltm: f(1.0),
        years: vec![year(24, 0.8), year(25, 1.0), year(26, 1.0), year(27, 1.0 + growth), year(28, 1.0 + growth), year(29, 1.0 + growth), year(30, 1.0 + growth)],
        saved: false,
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
    let want = (10.0 * g("Ebitda.LTM") - claims) / g("SharesNow");
    assert!(close(g("CompsMid.EvEbitda"), want, 1e-12));
    assert!(close(g("CompsHigh.Pe"), g("StatUpper.Pe") * g("NetIncome.LTM") / g("SharesNow"), 1e-12));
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
        for k in ["TermLoan", "SeniorNotes", "BuyoutRevolver", "PikNotes"] {
            assert!(y(k) >= -1e-6 * scale, "{what} {p}: {k} is {}", y(k));
        }
        if i > 0 {
            let before = |k: &str| g(&format!("{k}.{}", columns[i - 1]));
            assert!(y("BuyoutCash") >= g("MinimumCash") - y("FundingGap") - 1e-9 * scale, "{what} {p}: cash {} below the minimum", y("BuyoutCash"));
            // Interest added to a balance is no cash, and the lenders' costs of a dividend come out of it.
            let borrowed = y("LineDrawn") - y("LoanDue") - y("LoanSwept") + y("RecapLoan");
            let roll = before("BuyoutCash") + y("BuyoutFlow") + borrowed - y("RecapFees") - y("RecapDiscount") - y("RecapDividend");
            assert!((roll - y("BuyoutCash")).abs() <= 1e-9 * scale, "{what} {p}: cash does not roll");
            // Every tranche: opening, added, drawn and repaid give the closing balance.
            for (opening, moves, closing) in [
                ("LineOpening", vec![("LineDrawn", 1.0)], "BuyoutRevolver"),
                ("LoanOpening", vec![("LoanInKind", 1.0), ("LoanDue", -1.0), ("LoanSwept", -1.0), ("RecapLoan", 1.0)], "TermLoan"),
                ("NotesOpening", vec![("NotesInKind", 1.0)], "SeniorNotes"),
                ("PikOpening", vec![("PikInterest", 1.0)], "PikNotes"),
            ] {
                assert_eq!(y(opening), before(closing), "{what} {p}: {opening}");
                let end = y(opening) + moves.iter().map(|(k, sign)| sign * y(k)).sum::<f64>();
                assert!((end - y(closing)).abs() <= 1e-9 * scale, "{what} {p}: {closing} is {}, its movements give {end}", y(closing));
            }
        }
    }
    let parts: f64 = ["FromGrowth", "FromMultiple", "FromDebt", "FromFees", "FromOutside"].iter().map(|k| g(k)).sum();
    assert!((parts - g("BuyoutGain")).abs() <= 1e-9 * g("OfferEquity"), "{what}: parts {parts}, gain {}", g("BuyoutGain"));
    let last = columns.last().unwrap();
    if g(&format!("ExitEquity.{last}")) >= 0.0 && g("EquityNeeded") > 0.0 {
        let taken = g(&format!("DividendsToDate.{last}")) * g("SponsorPart") + g(&format!("SponsorProceeds.{last}"));
        assert!((taken - g("SponsorEquity") - g("SponsorGain")).abs() <= 1e-9 * g("OfferEquity").max(g("UsesTotal")), "{what}: the sponsor takes {taken}");
        assert!(close(taken / g("SponsorEquity"), g("SponsorMultiple"), 1e-12), "{what}");
    }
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
        let (recap2, recap4) = (format!("RecapTurns.{}", buyout_columns(&m)[2]), format!("RecapTurns.{}", buyout_columns(&m)[4]));
        let names = [
            "OfferPremium", "TermTurns", "NoteTurns", "PikTurns", "Sweep", "GrowthShift", "MarginShift", "TermSpread", "Amortize", "DebtFee", "ExitShift", "CoverageCovenant", "RolloverShare", "OptionPool",
            "TermDiscount", "NoteDiscount", "PikDiscount", "TermInKind", "NoteInKind", "PikInKind", &recap2, &recap4,
        ];
        let mut s = m.start.clone();
        let mut x = 2463534242u64;
        for round in 0..120 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            let k = names[(x % names.len() as u64) as usize];
            let size = if k.ends_with("Turns") || k == "ExitShift" { 2.0 } else if k.ends_with("InKind") { 1.0 } else { 0.1 };
            let to = m.model.get(&m.start, m.model.find(k).unwrap()) + size * (((x >> 32) % 200) as f64 / 100.0 - 1.0);
            let to = if k == "GrowthShift" || k == "MarginShift" || k == "ExitShift" { to } else { to.max(0.0) };
            s = set(&m, &s, &[(k, if k == "Sweep" || k.ends_with("InKind") { to.min(1.0) } else { to })]);
            if m.model.loop_errors(&s).is_empty() {
                check_buyout(&m, &s, &format!("{t} edit {round} of {k}"));
            }
        }
    }
}

#[test]
fn paying_the_highest_price_gives_exactly_the_target_return() {
    for (t, shared) in INDUSTRIAL.iter().flat_map(|t| [(*t, false), (*t, true)]) {
        let m = build(t, 100.0);
        let mut s = funded(&m);
        if shared {
            // Everything that stands between the business and the sponsor.
            let years = buyout_columns(&m);
            s = set(&m, &s, &everything(&years).iter().map(|(k, x)| (k.as_str(), *x)).collect::<Vec<_>>());
        }
        for (key, target) in [("MaxPrice", 0.20), ("MaxPriceLow", 0.25), ("MaxPriceHigh", 0.15)] {
            let p = v(&m, &s, key);
            if p.is_nan() {
                // Either a sale leaves nothing, or even shares that cost next to nothing return too little.
                let end = v(&m, &s, &format!("ExitEquity.{}", buyout_columns(&m).last().unwrap()));
                let free = set(&m, &s, &[("OfferPremium", -0.9999)]);
                assert!(end <= 0.0 && !shared || !(v(&m, &free, "SponsorIrr") >= target), "{t} {key}: there is a price that would do");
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

/// Every feature of the deal that is off to begin with.
fn everything(years: &[String]) -> Vec<(String, f64)> {
    let mut out: Vec<(String, f64)> = [("RolloverShare", 0.15), ("OptionPool", 0.1), ("TermDiscount", 0.02), ("NoteDiscount", 0.03), ("PikDiscount", 0.05), ("TermInKind", 0.25), ("NoteInKind", 0.5), ("PikInKind", 0.6)].map(|(k, x)| (k.to_string(), x)).to_vec();
    out.extend([(format!("RecapTurns.{}", years[2]), 0.5), (format!("RecapTurns.{}", years[4]), 1.0)]);
    out
}

/// Moves one assumption until a figure of the model is what it should be.
fn solve(m: &CompanyModel, s: &State, lever: &str, (mut lo, mut hi): (f64, f64), short: impl Fn(&State) -> f64) -> State {
    let up = short(&set(m, s, &[(lever, hi)])) > short(&set(m, s, &[(lever, lo)]));
    for _ in 0..80 {
        let mid = (lo + hi) / 2.0;
        if (short(&set(m, s, &[(lever, mid)])) > 0.0) == up { hi = mid } else { lo = mid }
    }
    let at = set(m, s, &[(lever, (lo + hi) / 2.0)]);
    assert!(short(&at).abs() < 1e-9, "{lever} does not get there: {}", short(&at));
    at
}

/// uplevered.com, management equity: 80.0 put in is worth 245.3 after five years, and managers
/// get 8% of what is above the 80.0. The model is brought to the same multiple, and so to the same answers.
#[test]
fn an_option_pool_takes_what_a_published_example_says() {
    let m = build("KO", 90.0);
    let last = buyout_columns(&m)[5].clone();
    let s = solve(&m, &m.start, "OfferPremium", (-0.9, 1.0), |s| v(&m, s, "SponsorMultiple") - 245.3 / 80.0);
    assert!((v(&m, &s, "SponsorIrr") - 0.251).abs() < 0.0005);
    let s = set(&m, &s, &[("OptionPool", 0.08)]);
    assert!((v(&m, &s, "SponsorMultiple") - 2.90).abs() < 0.005 && (v(&m, &s, "SponsorIrr") - 0.237).abs() < 0.0005, "{}", v(&m, &s, "SponsorIrr"));
    assert!((80.0 * v(&m, &s, &format!("PoolPaid.{last}")) / v(&m, &s, "SponsorEquity") - 13.224).abs() < 1e-6);
    // Worth less than was put in, the options are worth nothing.
    let s = solve(&m, &s, "OfferPremium", (-0.9, 30.0), |s| v(&m, s, "SponsorMultiple") - 0.9);
    assert_eq!(v(&m, &s, &format!("PoolPaid.{last}")), 0.0);
}

/// wallstreetplaybook.org, paper LBO with a management rollover: equity of 100, of which managers roll 20,
/// is worth 240 at the sale. The sponsor gets 192 for 80 and managers 48 for 20.
#[test]
fn rolled_shares_earn_what_the_sponsor_earns() {
    let m = build("KO", 90.0);
    let last = buyout_columns(&m)[5].clone();
    let s = solve(&m, &m.start, "OfferPremium", (-0.9, 1.0), |s| v(&m, s, "SponsorMultiple") - 2.4);
    let whole = v(&m, &s, "SponsorEquity");
    let s = set(&m, &s, &[("RolloverShare", 0.2)]);
    let g = |k: &str| 100.0 * v(&m, &s, k) / whole;
    assert!(close(g("EquityNeeded"), 100.0, 1e-9) && close(g("RolledEquity"), 20.0, 1e-9) && close(g("SponsorEquity"), 80.0, 1e-9));
    assert!(close(g(&format!("SponsorProceeds.{last}")), 192.0, 1e-9) && close(g(&format!("ExitEquity.{last}")), 240.0, 1e-9));
    assert!(close(v(&m, &s, "SponsorMultiple"), 2.4, 1e-9));
}

/// wallstreetplaybook.org, paper LBO with a dividend recap: 40 for every 100 put in is paid out after
/// two years and 150 is left after five, which returns 1.9 times and 16.3% a year.
#[test]
fn a_dividend_paid_with_new_debt_returns_what_a_published_example_says() {
    let m = build("KO", 90.0);
    let years = buyout_columns(&m);
    let turns = format!("RecapTurns.{}", years[2]);
    let mut s = solve(&m, &m.start, "OfferPremium", (-0.9, 1.0), |s| v(&m, s, "SponsorMultiple") - 1.9);
    let paid = |s: &State| v(&m, s, &format!("DividendsToDate.{}", years[5])) / v(&m, s, "SponsorEquity") - 0.4;
    let left = |s: &State| v(&m, s, &format!("SponsorProceeds.{}", years[5])) / v(&m, s, "SponsorEquity") - 1.5;
    for _ in 0..30 {
        s = solve(&m, &s, &turns, (0.0, 20.0), paid);
        let near = v(&m, &s, "OfferPremium");
        s = solve(&m, &s, "OfferPremium", (near - 0.1, near + 0.1), left);
    }
    assert!(paid(&s).abs() < 1e-7, "{}", paid(&s));
    assert!((v(&m, &s, "SponsorMultiple") - 1.9).abs() < 1e-6);
    assert!((v(&m, &s, "SponsorIrr") - 0.163).abs() < 0.0005, "{}", v(&m, &s, "SponsorIrr"));
    // The lenders' costs come out of the loan, and the loan starts to cost interest the year after.
    let y = |k: &str, i: usize| v(&m, &s, &format!("{k}.{}", years[i]));
    assert!(close(y("RecapLoan", 2), v(&m, &s, &turns) * y("BuyoutEbitda", 2), 1e-12));
    assert!(close(y("RecapDividend", 2), y("RecapLoan", 2) * 0.98, 1e-12));
    let without = set(&m, &s, &[(&turns, 0.0)]);
    assert_eq!(v(&m, &without, &format!("BuyoutInterest.{}", years[2])), y("BuyoutInterest", 2));
    assert!(y("BuyoutInterest", 3) > v(&m, &without, &format!("BuyoutInterest.{}", years[3])));
}

/// A loan of 1,000 at 98 with 15 of fees brings in 965 (ibinterviewquestions.com), and a discount of 20,000 on
/// 1,000,000 costs 4,000 in each of five years (wallstreetprep.com). Interest is still paid on the whole.
#[test]
fn a_loan_issued_below_par_brings_in_less_and_the_rest_is_written_off() {
    let m = build("KO", 90.0);
    let years = buyout_columns(&m);
    let s = set(&m, &m.start, &[("NoteTurns", 0.0), ("PikTurns", 0.0), ("TermDiscount", 0.02), ("DebtFee", 0.015), ("FeeYears", 5.0), ("InterestLimit", 10.0)]);
    let g = |k: &str| v(&m, &s, k);
    let loan = g(&format!("TermLoan.{}", years[0]));
    assert!(close(g("NewDebt"), loan, 1e-12), "the balance is what has to be repaid");
    assert!(close((loan - g("IssueDiscount") - g("FinancingFees")) / loan, 0.965, 1e-12));
    for y in &years[1..] {
        assert!(close(g(&format!("DiscountWrittenOff.{y}")) / loan, 0.004, 1e-9), "{y}");
    }
    assert!(g(&format!("DiscountLeft.{}", years[5])).abs() < 1.0);
    let at_par = set(&m, &s, &[("TermDiscount", 0.0)]);
    assert!(close(g("EquityNeeded") - v(&m, &at_par, "EquityNeeded"), 0.02 * loan, 1e-9), "the sponsor makes up for it");
    let first = format!("InterestAllowed.{}", years[1]);
    assert!(close(g(&first) - v(&m, &at_par, &first), 0.004 * loan, 1e-2), "it is interest for tax");
}

#[test]
fn interest_in_kind_is_added_instead_of_paid() {
    let m = build("KO", 90.0);
    let years = buyout_columns(&m);
    let s = set(&m, &m.start, &[("AverageInterest", 0.0), ("TermInKind", 0.5), ("NoteInKind", 1.0), ("PikInKind", 0.0)]);
    let y = |s: &State, k: &str| v(&m, s, &format!("{k}.{}", years[1]));
    let open = |k: &str| v(&m, &s, &format!("{k}.{}", years[0]));
    let (loan, notes, pik) = (open("TermLoan"), open("SeniorNotes"), open("PikNotes"));
    assert!(close(y(&s, "LoanInKind"), 0.5 * loan * y(&s, "TermRate"), 1e-12));
    assert!(close(y(&s, "SeniorNotes"), notes * (1.0 + v(&m, &s, "NoteRate")), 1e-12));
    assert_eq!(y(&s, "PikNotes"), pik);
    let undrawn = v(&m, &s, "RevolverFee") * v(&m, &s, "RevolverLimit");
    assert!(close(y(&s, "BuyoutInterest"), 0.5 * loan * y(&s, "TermRate") + pik * v(&m, &s, "PikRate") + undrawn, 1e-12));
}

#[test]
fn what_a_deal_leaves_out_changes_nothing() {
    let m = build("HD", 330.0);
    for k in ["RolloverShare", "OptionPool", "TermDiscount", "NoteDiscount", "PikDiscount", "TermInKind", "NoteInKind"] {
        assert_eq!(at(&m, k), 0.0, "{k}");
    }
    assert_eq!((at(&m, "PikInKind"), at(&m, "SponsorPart")), (1.0, 1.0));
    let years = buyout_columns(&m);
    for (i, p) in years.iter().enumerate().skip(1) {
        assert_eq!(at(&m, &format!("RecapTurns.{p}")), 0.0);
        let times = at(&m, &format!("ExitEquity.{p}")) / at(&m, "SponsorEquity");
        assert!(close(at(&m, &format!("Irr.{p}")), times.powf(1.0 / i as f64) - 1.0, 1e-12));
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
    for x in [&mut p.basic, &mut p.claims, &mut p.preferred, &mut p.outside, &mut p.debt, &mut p.cash, &mut p.assets, &mut p.goodwill, &mut p.book_equity] {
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
    (p.basic, p.claims, p.debt) = (None, None, None);
    // Saved before its claims were kept one by one.
    let old = Party { preferred: None, outside: None, ..p.clone() };
    for (p, gap) in [(p, "OtherDebt.HD"), (old, "OtherClaims.HD")] {
        for (id, m) in [(SheetId::Merger, with("KO", 93.59, vec![], Some(p.clone()))), (SheetId::Peers, with("KO", 93.59, vec![p.clone()], None))] {
            let sheet = m.sheets.iter().find(|s| s.id == id).unwrap();
            for key in ["OtherShares.HD", gap] {
                let c = m.model.find(key).unwrap();
                assert!(sheet.rows.iter().any(|r| r.cells == [Some(c)]), "{key} is not on the {} screen", sheet.title);
            }
            // Typing them is enough to value it.
            let s = set(&m, &m.start, &[("OtherShares.HD", 1e9), (gap, 50e9)]);
            assert!(v(&m, &s, "PeerEv.HD").is_finite());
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

/// ibinterviewquestions.com, contribution analysis: revenue of 8 and 12 is a part of 40%, equal EBITDA one of half,
/// and 55% for a buyer with 100 shares of a target with 80 takes 1.0227 of its shares for each (the page rounds to 1.025).
/// corporatefinanceinstitute.com, share exchange ratio: 17.30 with a premium of 25%, paid in shares worth 11.75, is 1.84 of them.
#[test]
fn contribution_and_exchange_ratios_match_published_examples() {
    let alone = build("KO", 11.75);
    let first = merger_years(&with("KO", 11.75, vec![], Some(made_up("TGT", 1200.0, 150.0, 80.0, 0.0))))[0].clone();
    let mut t = made_up("TGT", 1200.0, 150.0, 80.0, 0.0);
    let own = |k: &str| at(&alone, &format!("{k}.{first}"));
    for y in &mut t.years {
        y.f = Figures { revenue: Some(1.5 * own("Revenue")), ebitda: Some(own("Ebitda")), ebit: Some(own("OperatingIncome")), net_income: Some(own("NetIncome") * 45.0 / 55.0) };
    }
    t.price = Some(17.30);
    let m = with("KO", 11.75, vec![], Some(t.clone()));
    t.basic = Some(0.8 * at(&m, "BuyerShares"));
    let m = with("KO", 11.75, vec![], Some(t));
    let s = set(&m, &m.start, &[("DealPremium", 0.25), ("StockShare", 1.0)]);
    let g = |k: &str| v(&m, &s, k);
    assert!(close(g("ContributionRevenue"), 0.4, 1e-12) && close(g("ContributionEbitda"), 0.5, 1e-12) && close(g("ContributionNetIncome"), 0.55, 1e-12));
    assert!(close(g("RatioNetIncome"), (100.0 / 0.55 - 100.0) / 80.0, 1e-12));
    assert!(close(g("ExchangeRatio"), 21.625 / 11.75, 1e-12) && close(g("RatioOffered"), g("ExchangeRatio"), 1e-12));
    // At the ratio of the deal the holders own what the count of shares says, and paying in stock alone changes nothing.
    assert!(close(g("HoldersShare"), 1.0 / (1.0 + 0.8 * g("ExchangeRatio")), 1e-12));
    assert!(close(g("HoldersShare"), g("HoldersInStock"), 1e-12) && close(g("HoldersShare") + g("TargetHolders"), 1.0, 1e-12));
}

/// Two companies valued at the same multiple of EBITDA: what each brings, less its own debt, is what each is worth.
#[test]
fn contribution_takes_account_of_each_companys_debt() {
    let alone = build("KO", 90.0);
    let mut t = target(15.0);
    let ratio = at(&alone, "Ebitda.FY27E") / at(&alone, "MarketEnterprise");
    let ev = t.price.unwrap() * t.basic.unwrap() + t.claims.unwrap();
    for y in &mut t.years {
        y.f.ebitda = Some(ratio * ev);
    }
    let m = with("KO", 90.0, vec![], Some(t));
    assert_eq!(merger_years(&m)[0], "FY27E");
    assert!((at(&m, "ContributionEbitda") - at(&m, "ContributionCap")).abs() > 1e-9, "debt makes a difference");
    assert!(close(at(&m, "HeldEbitda"), at(&m, "ContributionCap"), 1e-12), "{} {}", at(&m, "HeldEbitda"), at(&m, "ContributionCap"));
}

#[test]
fn a_mergers_sources_are_its_uses() {
    let m = with("KO", 90.0, vec![], Some(target(15.0)));
    for edits in [vec![], vec![("StockShare", 0.0), ("CashUsed", 5e8)], vec![("StockShare", 1.0), ("DealFee", 0.03)], vec![("DealPremium", -0.2), ("CashUsed", 1e15), ("StockShare", 0.4)]] {
        let s = set(&m, &m.start, &edits);
        let g = |k: &str| v(&m, &s, k);
        let debt = target(15.0).debt.unwrap();
        assert!(close(g("DealUses"), g("DealEquity") + g("DealFees") + debt, 1e-12), "{edits:?}");
        assert!(close(g("DealSources"), g("DealUses"), 1e-12), "{edits:?}");
        assert!(close(g("DealMultiple"), g("DealEnterprise") / target(15.0).ltm.ebitda.unwrap(), 1e-12));
        assert!(close(g("DealPe"), g("DealEquity") / target(15.0).ltm.net_income.unwrap(), 1e-12));
    }
}

// --- Peers, step by step ------------------------------------------------------------------

/// wallstreetplaybook.org, diluted shares in an equity value bridge: 100m shares at $20 and 10m options at $12, whose
/// holders pay in $120m that buys back 6m. That leaves 104m shares worth $2,080m, and with 400 of debt less 100 of cash $2,380m.
#[test]
fn a_share_price_becomes_an_enterprise_value_as_in_a_published_example() {
    let mut p = made_up("AAA", 1200.0, 150.0, 80.0, 0.02);
    (p.price, p.options, p.debt, p.cash, p.outside, p.claims) = (Some(20.0), Some((10.0, 12.0)), Some(400.0), Some(100.0), Some(0.0), Some(300.0));
    let mut dear = p.clone();
    (dear.ticker, dear.options) = ("BBB".into(), Some((10.0, 25.0)));
    let mut awarded = p.clone();
    (awarded.ticker, awarded.options, awarded.unvested, awarded.preferred, awarded.claims) = ("CCC".into(), None, Some(3.0), Some(50.0), Some(350.0));
    let m = with("KO", 90.0, vec![p, dear, awarded], None);
    let g = |k: &str| at(&m, k);
    assert!(close(g("PeerDiluted.AAA"), 104.0, 1e-12) && close(g("PeerCap.AAA"), 2080.0, 1e-12) && close(g("PeerEv.AAA"), 2380.0, 1e-12));
    assert_eq!(g("PeerDiluted.BBB"), 100.0, "nobody uses an option to buy above the market price");
    assert!(close(g("PeerDiluted.CCC"), 103.0, 1e-12) && close(g("PeerEv.CCC"), 2060.0 + 350.0, 1e-12));
    // The company itself is counted the same way.
    assert!(close(g("MarketCap"), g("Price") * g("SharesNow"), 1e-12));
    assert!(g("SharesNow") > g("BasicShares"));
}

/// The last full year, plus this year so far, less the same months of the year before.
#[test]
fn twelve_months_are_built_from_three_filed_figures() {
    let mut p = made_up("AAA", 1200.0, 150.0, 80.0, 0.02);
    let f = |x: f64| Figures { revenue: Some(500.0 * x), ebitda: Some(150.0 * x), ebit: Some(120.0 * x), net_income: Some(80.0 * x) };
    p.so_far = Some(SoFar { label: "9M FY26".into(), before: "9M FY25".into(), now: f(0.8), then: f(0.7) });
    p.ltm = f(1.1);
    let m = with("KO", 90.0, vec![p], None);
    let c = m.model.find("OtherRevenue.AAA LTM").unwrap();
    assert_eq!(m.model.cell(c).kind, tieout_engine::Kind::Formula);
    assert!(close(at(&m, "OtherRevenue.AAA LTM"), 500.0 + 400.0 - 350.0, 1e-12));
    assert!(close(at(&m, "PeerEvEbitda.AAA"), 1200.0 / 165.0, 1e-12));
    // xero.com, trailing twelve months: 200,000 in the last year, 60,000 so far and 50,000 by then a year ago make 210,000.
    let s = set(&m, &m.start, &[("OtherRevenue.AAA FY25", 200e3), ("OtherRevenue.AAA 9M FY26", 60e3), ("OtherRevenue.AAA 9M FY25", 50e3)]);
    assert!(close(v(&m, &s, "OtherRevenue.AAA LTM"), 210e3, 1e-12));
    // A model gives the pieces of its own twelve months, and they add up to them.
    for t in INDUSTRIAL {
        let m = build(t, 80.0);
        let p = Party::from_model(&m);
        let Some(x) = &p.so_far else { continue };
        let year = p.years.iter().rfind(|y| y.actual).unwrap().f;
        for of in [|f: &Figures| f.revenue, |f: &Figures| f.ebitda, |f: &Figures| f.ebit, |f: &Figures| f.net_income] {
            if let (Some(y), Some(a), Some(b), Some(all)) = (of(&year), of(&x.now), of(&x.then), of(&p.ltm)) {
                assert!((y + a - b - all).abs() <= 1e-9 * y.abs().max(1.0), "{t}: {y} + {a} - {b} is not {all}");
            }
        }
    }
}

/// wallstreetprep.com, levered and unlevered beta: betas of 1.00, 1.20 and 0.80 with debt of 120, 50 and 200 on equity of
/// 600, 500 and 400, taxed at 35%, are 0.88, 1.13 and 0.60 without debt.
#[test]
fn peers_betas_without_their_debt_match_a_published_example() {
    let peers = [("AAA", 1.0, 120.0, 600.0), ("BBB", 1.2, 50.0, 500.0), ("CCC", 0.8, 200.0, 400.0)].map(|(t, beta, debt, equity)| {
        let mut p = made_up(t, 1200.0, 150.0, 80.0, 0.02);
        (p.beta, p.debt, p.basic, p.cash, p.outside) = (Some(beta), Some(debt), Some(equity / 10.0), Some(0.0), Some(0.0));
        p.claims = Some(debt);
        p
    });
    let m = with("KO", 90.0, peers.to_vec(), None);
    let s = set(&m, &m.start, &[("MarginalTax", 0.35)]);
    let g = |k: &str| v(&m, &s, k);
    for (t, want) in [("AAA", 0.885), ("BBB", 1.127), ("CCC", 0.604)] {
        assert!((g(&format!("PeerUnlevered.{t}")) - want).abs() < 0.0005, "{t}: {}", g(&format!("PeerUnlevered.{t}")));
    }
    // The middle one carries this company's debt.
    let here = g("PeerUnlevered.AAA") * (1.0 + 0.65 * g("DebtToEquity"));
    assert!(close(g("PeersBeta"), here, 1e-12));
    let ke = g("RiskFree") + here * g("EquityPremium");
    assert!(close(g("PeersCostOfEquity"), ke, 1e-12));
    assert!(close(g("PeersWacc") - g("Wacc"), g("EquityShare") * (ke - g("CostOfEquity")), 1e-9));
}

#[test]
fn operating_statistics_stand_beside_the_multiples() {
    let m = with("KO", 90.0, trio(), None);
    let g = |k: &str| at(&m, k);
    assert!(close(g("PeerEbitMargin.AAA"), 0.24, 1e-12) && close(g("PeerNetMargin.AAA"), 0.16, 1e-12));
    assert!(close(g("PeerDebtToEbitda.AAA"), 2.0, 1e-12) && close(g("PeerNetDebtToEbitda.BBB"), 2.0, 1e-12));
    assert!(close(g("PeerReturnOnBook.CCC"), -20.0 / 700.0, 1e-12) && close(g("StatMedian.ReturnOnBook"), 50.0 / 700.0, 1e-12));
    assert!(close(g("PeerGrowthPast.AAA"), 0.25, 1e-12));
    assert!(close(g("OwnEbitMargin"), g("OperatingIncome.LTM") / g("Revenue.LTM"), 1e-12));
    assert!(close(g("OwnDebtToEbitda"), g("Debt") / g("Ebitda.LTM"), 1e-12));
}

#[test]
fn a_company_saved_before_the_steps_were_kept_still_compares() {
    let mut old = serde_json::to_value(made_up("AAA", 1200.0, 150.0, 80.0, 0.02)).unwrap();
    for k in ["preferred", "outside", "beta", "so_far"] {
        old.as_object_mut().unwrap().remove(k);
    }
    let p: Party = serde_json::from_value(old).unwrap();
    let m = with("KO", 90.0, vec![p], None);
    assert!(close(at(&m, "PeerEvEbitda.AAA"), 8.0, 1e-12));
}
