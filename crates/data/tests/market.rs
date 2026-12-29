use chrono::NaiveDate;
use tieout_data::market::*;

fn d(s: &str) -> NaiveDate {
    s.parse().unwrap()
}

/// Deterministic noise.
fn noise(n: usize, seed: u64) -> Vec<f64> {
    let mut x = seed;
    (0..n)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 11) as f64 / (1u64 << 53) as f64 - 0.5
        })
        .collect()
}

#[test]
fn regression_recovers_known_coefficients() {
    let (a, b, e) = (noise(400, 3), noise(400, 5), noise(400, 7));
    let y: Vec<f64> = (0..400).map(|i| 0.01 + 1.3 * a[i] - 0.4 * b[i] + 0.02 * e[i]).collect();
    let r = regress(&y, &[a, b]).unwrap();
    assert!((r.slopes[0] - 1.3).abs() < 0.01 && (r.slopes[1] + 0.4).abs() < 0.01);
    assert!((r.intercept - 0.01).abs() < 0.01 && r.r2 > 0.99);
    assert!(r.errors[0] > 0.0 && r.errors[0] < 0.01);
    // Two copies of one series cannot be told apart.
    let c = noise(400, 9);
    assert!(regress(&y, &[c.clone(), c]).is_none());
}

#[test]
fn beta_uses_whole_weeks_on_common_dates() {
    // The stock moves exactly twice the index, and is missing one day.
    let days: Vec<NaiveDate> = d("2024-01-01").iter_days().filter(|x| {
        use chrono::Datelike;
        x.weekday().num_days_from_monday() < 5
    }).take(300).collect();
    let n = noise(300, 11);
    let (mut p, mut q) = (100.0, 100.0);
    let (mut index, mut stock) = (vec![], vec![]);
    for (i, &day) in days.iter().enumerate() {
        p *= (0.02 * n[i]).exp();
        q *= (0.04 * n[i]).exp();
        index.push((day, p));
        if i != 57 {
            stock.push((day, q));
        }
    }
    let b = beta(&stock, &index).unwrap();
    assert!((b.raw - 2.0).abs() < 0.03, "{}", b.raw);
    assert!((b.adjusted - (2.0 * b.raw / 3.0 + 1.0 / 3.0)).abs() < 1e-12);
    assert!(b.weeks > 50);
}

#[test]
fn treasury_curve_reads_latest_day_in_any_order() {
    let csv = "Date,\"1 Mo\",\"1.5 Month\",\"10 Yr\",\"30 Yr\"\n12/22/2026,4.34,4.41,5.02,5.41\n12/23/2026,4.35,,5.03,5.42\n";
    let c = parse_treasury(csv.as_bytes()).unwrap();
    assert_eq!(c.date, d("2026-12-23"));
    assert_eq!(c.points, vec![(1.0 / 12.0, 0.0435), (10.0, 0.0503), (30.0, 0.0542)]);
    assert_eq!(c.at(10.0), 0.0503);
    assert!((c.at(20.0) - 0.05225).abs() < 1e-12);
    assert!(parse_treasury(b"<html>").is_err());
}

#[test]
fn quote_reads_price_date_in_exchange_time() {
    let j = r#"{"chart":{"result":[{"meta":{"regularMarketPrice":93.59,"regularMarketTime":1798059602,"currency":"USD","gmtoffset":-18000},
      "timestamp":[1797829200,1798059602],"indicators":{"quote":[{"close":[92.8,null]}],"adjclose":[{"adjclose":[92.78,null]}]}}],"error":null}}"#;
    let q = parse_quote(j.as_bytes()).unwrap();
    assert_eq!((q.price, q.date), (93.59, d("2026-12-23")));
    assert_eq!(q.history, vec![(d("2026-12-21"), 92.78)]);
    assert_eq!(q.range, Some((92.8, 93.59)), "today's price counts, dividends do not");
    let gone = r#"{"chart":{"result":null,"error":{"code":"Not Found","description":"No data found, symbol may be delisted"}}}"#;
    assert!(parse_quote(gone.as_bytes()).unwrap_err().contains("delisted"));
}

#[test]
fn spread_table_boundaries() {
    let t = SpreadTable {
        updated: None,
        rows: vec![(-1e5, "D2/D".into(), 0.19), (3.0, "A3/A-".into(), 0.0089), (8.5, "Aaa/AAA".into(), 0.004)],
    };
    assert_eq!(t.lookup(2.99).1, 0.19);
    assert_eq!(t.lookup(3.0).0, "A3/A-");
    assert_eq!(t.lookup(1e9).1, 0.004);
    assert_eq!(t.lookup(-50.0).1, 0.19);
}

#[test]
fn factor_file_stops_at_annual_section() {
    let csv = "Created by CRSP\n\n,Mkt-RF,SMB,HML,RMW,CMA,RF\n20261029,   -0.31,    0.83,    0.87,    0.76,    1.22,    0.02\n20261030,   -1.93,    0.38,    1.35,    2.26,    0.98,    0.02\n\nCopyright\n";
    let f = parse_factors(csv).unwrap();
    assert_eq!(f.len(), 2);
    assert_eq!(f[1].0, d("2026-10-30"));
    assert!((f[1].1[0] + 0.0193).abs() < 1e-15);
}

#[test]
fn every_mapped_industry_exists_in_the_published_table() {
    for sic in 100..9000 {
        let name = industry_for(sic);
        assert!(INDUSTRIES.contains(&name), "{sic} → {name}");
    }
    for (sic, want) in [(2080, "Beverage (Soft)"), (3571, "Computers/Peripherals"), (4011, "Transportation (Railroads)"),
        (4512, "Air Transport"), (5211, "Retail (Building Supply)"), (7372, "Software (System & Application)"),
        (2911, "Oil/Gas (Integrated)"), (3312, "Steel"), (2834, "Drugs (Pharmaceutical)"), (8062, "Hospitals/Healthcare Facilities")] {
        assert_eq!(industry_for(sic), want);
    }
}

/// Checks the parsers against the live sources. Run with `cargo test -- --ignored`.
#[test]
#[ignore = "needs the network"]
fn live_sources_parse() {
    let dir = std::env::temp_dir().join("tieout-live-test");
    let s = tieout_data::Store::new(dir, false, None);
    let m = MarketInputs::fetch(&s, "KO", 2080);
    assert!(m.problems.is_empty(), "{:?}", m.problems);
    let e = m.equity_premium.unwrap();
    let days = (chrono::Local::now().date_naive() - e.as_of.unwrap()).num_days();
    assert!((0..70).contains(&days), "the premium is dated {:?}", e.as_of);
    let erp = e.value;
    assert!((0.02..0.09).contains(&erp), "{erp}");
    let spreads = m.spreads.unwrap().value;
    assert_eq!(spreads.rows.len(), 15);
    assert!(spreads.lookup(4.0).0.contains("A-"));
    let i = m.industry.unwrap();
    let days = (chrono::Local::now().date_naive() - i.as_of.unwrap()).num_days();
    assert!((0..500).contains(&days), "industry averages are dated {:?}", i.as_of);
    let i = i.value;
    assert!(i.name == "Beverage (Soft)" && (0.2..1.5).contains(&i.unlevered_beta), "{i:?}");
    assert!((0.0..1.5).contains(&m.beta.unwrap().value.raw));
    let f = m.factors.unwrap().value;
    assert!(f.regression.slopes.len() == 5 && (0.0..0.2).contains(&f.premium), "{f:?}");
    println!("erp {erp} beta ok factors premium {} r2 {}", f.premium, f.regression.r2);
}

#[test]
fn splits_are_read_and_spin_offs_are_not_splits() {
    // Yahoo lists the price adjustment for a spin-off as an odd ratio. Share counts do not change.
    let j = br#"{"chart":{"result":[{"meta":{"gmtoffset":-18000},"events":{"splits":{
        "a":{"date":1763389800,"numerator":10.0,"denominator":1.0},
        "b":{"date":1605623400,"numerator":1054.0,"denominator":1000.0},
        "c":{"date":1598880600,"numerator":1.0,"denominator":8.0}}}}]}}"#;
    let s = parse_splits(j).unwrap();
    assert_eq!(s.iter().map(|x| (x.date.to_string(), x.ratio)).collect::<Vec<_>>(), [("2020-08-31".to_string(), 0.125), ("2025-11-17".to_string(), 10.0)]);
    assert!(parse_splits(br#"{"chart":{"result":[{"meta":{}}]}}"#).unwrap().is_empty());
    assert!(parse_splits(b"<html>").is_err());
}

#[test]
fn volatility_is_the_yearly_spread_of_daily_moves() {
    // Up 1% and down 1% in turn, in logs: a daily standard deviation of 1%.
    let day = |i: u64| d("2026-01-01") + chrono::Days::new(i);
    let swing: Vec<_> = (0..101).map(|i| (day(i), 100.0 * f64::exp(if i % 2 == 0 { 0.0 } else { 0.01 }))).collect();
    let v = tieout_data::market::volatility(&swing).unwrap();
    assert!((v - 0.01 * (252.0f64 * 100.0 / 99.0).sqrt()).abs() < 1e-12, "{v}");
    assert!(tieout_data::market::volatility(&swing[..50]).is_none());
}

#[test]
fn par_curve_reprices_each_semiannual_bond() {
    let c = Curve { date: d("2026-01-01"), points: vec![(0.5, 0.035), (2., 0.041), (10., 0.05)] };
    for k in 1..=20 {
        let term = k as f64 / 2.;
        let coupons = (1..=k).map(|i| c.discount(i as f64 / 2.).unwrap()).sum::<f64>() * c.at(term) / 2.;
        assert!((coupons + c.discount(term).unwrap() - 1.).abs() < 1e-12);
    }
}

#[test]
fn qr_recovers_near_collinear_exposures_and_rejects_rank_loss() {
    let a = noise(400, 1);
    let b: Vec<_> = noise(400, 2).iter().zip(&a).map(|(v, u)| u + 1e-7 * v).collect();
    let y: Vec<_> = a.iter().zip(&b).map(|(x, z)| 1. + 3. * x - 4. * z).collect();
    assert!(regress(&y, &[a.clone(), a.clone()]).is_none());
    let r = regress(&y, &[a, b]).unwrap();
    assert!((r.slopes[0] - 3.).abs() < 1e-6 && (r.slopes[1] + 4.).abs() < 1e-6);
}

#[test]
fn one_missing_price_costs_two_factor_intervals() {
    let dates: Vec<_> = (0..300).map(|i| d("2020-01-01") + chrono::Duration::days(i)).collect();
    let columns: Vec<_> = (1..=6).map(|k| noise(300, k)).collect();
    let factors: Vec<_> = dates.iter().enumerate().map(|(i, &day)| (day, std::array::from_fn(|k| columns[k][i] / 100.))).collect();
    let stock = dates.iter().enumerate().filter(|(i, _)| *i != 100).map(|(i, &day)| (day, 100. + i as f64)).collect();
    assert_eq!(factor_model(&stock, &factors).unwrap().days, 297);
}
