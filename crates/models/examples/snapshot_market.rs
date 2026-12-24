//! Prints the single dated market figures shipped for offline use.
//! `cargo run -p tieout-models --example snapshot_market -- KO 2080 COVERAGE ...`
use tieout_data::{Store, market::MarketInputs};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let store = Store::new(std::env::temp_dir().join("tieout-look"), false, None);
    let (mut out, mut splits) = (vec![], vec![]);
    for x in a.chunks(3) {
        let m = MarketInputs::fetch(&store, &x[0], x[1].parse().unwrap());
        assert!(m.problems.is_empty(), "{:?}", m.problems);
        let (q, i, b, s) = (m.quote.unwrap(), m.industry.unwrap(), m.beta.unwrap(), m.spreads.unwrap());
        // Older splits are already in every filing a model reads.
        let list: Vec<_> = m.splits.unwrap().value.iter().filter(|s| s.date.to_string().as_str() > "2014").map(|s| format!("[\"{}\", {}]", s.date, s.ratio)).collect();
        if !list.is_empty() {
            splits.push(format!("\"{}\": [{}]", x[0], list.join(", ")));
        }
        let (c, e) = (m.curve.unwrap(), m.equity_premium.unwrap());
        if out.is_empty() {
            let pts: Vec<_> = c.value.points.iter().filter(|p| [0.25, 2.0, 5.0, 10.0, 30.0].contains(&p.0)).map(|p| format!("[{}, {}]", p.0, p.1)).collect();
            let debt: Vec<_> = ["/B+", "/B-", "/CCC"].iter().map(|r| s.value.rows.iter().find(|x| x.1.ends_with(r)).unwrap()).map(|r| format!("[\"{}\", {}]", r.1, r.2)).collect();
            println!(
                "{{\n  \"date\": \"{}\",\n  \"treasury\": [{}],\n  \"equity_premium\": {:.4},\n  \"equity_premium_date\": \"{}\",\n  \"debt_spreads\": [{}],\n  \"companies\": {{",
                c.value.date,
                pts.join(", "),
                e.value,
                e.as_of.unwrap(),
                debt.join(", ")
            );
        }
        let (rating, spread) = s.value.lookup(x[2].parse().unwrap());
        let (low, high) = q.value.range.unwrap();
        out.push(format!(
            "    \"{}\": {{ \"price\": {:.2}, \"year\": [{low:.2}, {high:.2}], \"industry\": \"{}\", \"firms\": {}, \"unlevered_beta\": {:.2}, \"beta\": {:.2}, \"beta_error\": {:.2}, \"weeks\": {}, \"rating\": \"{rating}\", \"spread\": {spread} }}",
            x[0], q.value.price, i.value.name, i.value.firms, i.value.unlevered_beta, b.value.raw, b.value.error, b.value.weeks
        ));
    }
    println!("{}\n  }},\n  \"splits\": {{ {} }}\n}}", out.join(",\n"), splits.join(", "));
}
