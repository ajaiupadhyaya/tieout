//! Prints the single dated market figures shipped for offline use.
//! `cargo run -p tieout-models --example snapshot_market -- KO 2080 ...`
use tieout_data::{Store, market::MarketInputs};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let store = Store::new(std::env::temp_dir().join("tieout-look"), false, None);
    let (mut out, mut splits) = (vec![], vec![]);
    for x in a.chunks(2) {
        let m = MarketInputs::fetch(&store, &x[0], x[1].parse().unwrap());
        assert!(m.problems.is_empty(), "{:?}", m.problems);
        let (q, i, b, s) = (m.quote.unwrap(), m.industry.unwrap(), m.beta.unwrap(), m.spreads.unwrap());
        // Older splits are already in every filing a model reads.
        let splits_date=serde_json::json!(m.splits.as_ref().and_then(|x|x.as_of));
        let list: Vec<_> = m.splits.unwrap().value.iter().filter(|s| s.date.to_string().as_str() > "2014").map(|s| format!("[\"{}\", {}]", s.date, s.ratio)).collect();
        if !list.is_empty() {
            splits.push(format!("\"{}\": [{}]", x[0], list.join(", ")));
        }
        let (c, e) = (m.curve.unwrap(), m.equity_premium.unwrap());
        if out.is_empty() {
            let pts: Vec<_> = c.value.points.iter().map(|p| format!("[{}, {}]", p.0, p.1)).collect();
            let debt: Vec<_> = s.value.rows.iter().map(|r| format!("[{}, \"{}\", {}]", r.0, r.1, r.2)).collect();
            println!(
                "{{\n  \"retrieved\": \"{}\", \"ratings_date\": {},\n  \"date\": \"{}\",\n  \"treasury\": [{}],\n  \"equity_premium\": {:.4},\n  \"equity_premium_date\": \"{}\",\n  \"ratings\": [{}],\n  \"companies\": {{",
                chrono::Utc::now().to_rfc3339(),
                serde_json::json!(s.as_of),
                c.value.date,
                pts.join(", "),
                e.value,
                e.as_of.unwrap(),
                debt.join(", ")
            );
        }
        let (low, high) = q.value.range.unwrap();
        out.push(format!(
            "    \"{}\": {{ \"price_date\": \"{}\", \"currency\": \"{}\", \"industry_date\": {}, \"beta_date\": {}, \"splits_date\": {splits_date}, \"price\": {:.2}, \"year\": [{low:.2}, {high:.2}], \"volatility\": {:.3}, \"industry\": \"{}\", \"firms\": {}, \"unlevered_beta\": {:.2}, \"levered_beta\": {:.2}, \"beta\": {:.2}, \"beta_error\": {:.2}, \"weeks\": {} }}",
            x[0], q.value.date,q.value.currency,serde_json::json!(i.as_of),serde_json::json!(b.as_of),q.value.price, q.value.volatility.unwrap(), i.value.name, i.value.firms, i.value.unlevered_beta, i.value.levered_beta, b.value.raw, b.value.error, b.value.weeks
        ));
    }
    println!("{}\n  }},\n  \"splits\": {{ {} }}\n}}", out.join(",\n"), splits.join(", "));
}
