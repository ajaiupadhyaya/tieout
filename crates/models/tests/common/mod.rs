#![allow(dead_code)]
use std::io::Read;
use tieout_data::market::*;
use tieout_data::{Company, Statements};
use tieout_models::{CompanyModel, Options};

pub const BANKS: [&str; 7] = ["JPM", "BAC", "WFC", "GS", "PNC", "USB", "SCHW"];
pub const INDUSTRIAL: [&str; 16] = [
    "AAPL", "CAT", "COST", "DAL", "F", "GOOGL", "HCA", "HD", "KO", "MSFT", "NFLX", "NUE", "PFE", "UNP", "WMT", "XOM",
];

/// The company as if its filings had left some lines out at one date, or always with `*`.
pub fn company_without(t: &str, tags: &[&str], end: &str) -> Company {
    let (facts, index) = files(t);
    let mut v: serde_json::Value = serde_json::from_slice(&facts).unwrap();
    for tag in tags {
        let Some(found) = v["facts"]["us-gaap"].get_mut(*tag) else { continue };
        for list in found["units"].as_object_mut().into_iter().flat_map(|u| u.values_mut()) {
            list.as_array_mut().unwrap().retain(|f| end != "*" && f["end"] != end);
        }
    }
    Company::parse(&serde_json::to_vec(&v).unwrap(), &index).unwrap()
}

/// The company as if it had never used any tag whose name contains one of these words.
pub fn company_without_words(t: &str, words: &[&str]) -> Company {
    let (facts, index) = files(t);
    let mut v: serde_json::Value = serde_json::from_slice(&facts).unwrap();
    v["facts"]["us-gaap"].as_object_mut().unwrap().retain(|tag, _| !words.iter().any(|w| tag.contains(w)));
    Company::parse(&serde_json::to_vec(&v).unwrap(), &index).unwrap()
}

/// The company as if it filed its share count for each class only, which leaves it out.
pub fn company_without_count(t: &str) -> Company {
    let (facts, index) = files(t);
    let mut v: serde_json::Value = serde_json::from_slice(&facts).unwrap();
    v["facts"]["dei"].as_object_mut().unwrap().remove("EntityCommonStockSharesOutstanding");
    v["facts"]["us-gaap"].as_object_mut().unwrap().remove("CommonStockSharesOutstanding");
    Company::parse(&serde_json::to_vec(&v).unwrap(), &index).unwrap()
}

pub fn company(t: &str) -> Company {
    let (facts, index) = files(t);
    Company::parse(&facts, &index).unwrap()
}

fn files(t: &str) -> (Vec<u8>, Vec<u8>) {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../data/fixtures");
    let mut facts = vec![];
    flate2::read::GzDecoder::new(std::fs::File::open(format!("{dir}/facts/{t}.json.gz")).unwrap())
        .read_to_end(&mut facts)
        .unwrap();
    (facts, std::fs::read(format!("{dir}/submissions/{t}.json")).unwrap())
}

fn seen<T>(value: T) -> Option<Observed<T>> {
    Some(Observed { value, source: "test".into(), as_of: "2026-12-23".parse().ok(), stale: false })
}

/// Round numbers near the market of December 2026. Prices are placeholders:
/// these tests check the arithmetic, not any company's worth.
pub fn market(price: f64) -> MarketInputs {
    let date = "2026-12-23".parse().unwrap();
    let rows = [(-1e5, "D2/D", 0.19), (0.2, "C2/C", 0.16), (0.65, "Ca2/CC", 0.1261), (0.8, "Caa/CCC", 0.0885),
        (1.25, "B3/B-", 0.0509), (1.5, "B2/B", 0.0321), (1.75, "B1/B+", 0.0275), (2.0, "Ba2/BB", 0.0184),
        (2.25, "Ba1/BB+", 0.0138), (2.5, "Baa2/BBB", 0.0111), (3.0, "A3/A-", 0.0089), (4.25, "A2/A", 0.0078),
        (5.5, "A1/A+", 0.007), (6.5, "Aa2/AA", 0.0055), (8.5, "Aaa/AAA", 0.004)];
    MarketInputs {
        quote: seen(Quote { price, date, currency: "USD".into(), history: vec![], range: Some((0.8 * price, 1.2 * price)), volatility: Some(0.25) }),
        curve: seen(Curve { date, points: vec![(0.25, 0.0446), (10.0, 0.0503), (30.0, 0.0542)] }),
        equity_premium: seen(0.0397),
        spreads: seen(SpreadTable { updated: None, rows: rows.map(|(a, b, c)| (a, b.to_string(), c)).to_vec() }),
        industry: seen(IndustryBeta { name: "Test".into(), firms: 30.0, unlevered_beta: 0.9, levered_beta: 1.0 }),
        beta: seen(Beta { raw: 1.1, adjusted: 1.0667, error: 0.1, r2: 0.3, weeks: 260 }),
        ..Default::default()
    }
}

pub fn build(t: &str, price: f64) -> CompanyModel {
    build_with(t, price, &Options::default())
}
pub fn build_with(t: &str, price: f64, o: &Options) -> CompanyModel {
    let c = company(t);
    let s = Statements::from_company(&c, 10).unwrap();
    CompanyModel::build(&c, &s, &market(price), o).unwrap()
}

pub fn close(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol * a.abs().max(b.abs()).max(1e-9)
}
