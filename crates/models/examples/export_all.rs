//! Writes workbooks for `checks/verify.py`: every test company, at its defaults and
//! under a stress that brings losses, a drawn revolver and loss carry-forwards. Each has
//! three other test companies as peers and one as a target, kept beside it as JSON.
#[path = "../tests/common/mod.rs"]
mod common;

use tieout_models::{Options, Party};

fn main() {
    let dir = std::path::PathBuf::from(std::env::args().nth(1).expect("give a folder to write to"));
    std::fs::create_dir_all(&dir).unwrap();
    let all = common::INDUSTRIAL;
    let parties: Vec<Party> = std::thread::scope(|s| {
        let jobs: Vec<_> = all.map(|t| s.spawn(move || Party::from_model(&common::build(t, 80.0)))).into_iter().collect();
        jobs.into_iter().map(|j| j.join().unwrap()).collect()
    });
    std::thread::scope(|s| {
        for (i, t) in all.into_iter().enumerate() {
            let (dir, parties) = (&dir, &parties);
            s.spawn(move || {
                let near = |n: usize| parties[(i + n) % parties.len()].clone();
                // The target is one of the peers for every other company.
                let o = Options { peers: vec![near(1), near(2), near(5)], target: Some(near(if i % 2 == 0 { 2 } else { 3 })), ..Default::default() };
                let about = serde_json::json!({ "peers": o.peers, "target": o.target });
                std::fs::write(dir.join(format!("{t}.json")), about.to_string()).unwrap();
                let m = common::build_with(t, 100.0, &o);
                let find = |k: &str| m.model.find(k).unwrap();
                let mut base = m.start.clone();
                if m.model.get(&base, find("Debt")).is_nan() {
                    m.model.set(&mut base, &[(find("Debt"), 150e9)]);
                }
                std::fs::write(dir.join(format!("{t}.base.xlsx")), m.to_xlsx(&base).unwrap()).unwrap();
                let mut hard = base.clone();
                let year = |k: &str, i: usize| find(&format!("{k}.{}", m.forecast_labels[i]));
                let revenue = m.model.get(&base, find(&format!("Revenue.{}", m.last_actual)));
                m.model.set(&mut hard, &[
                    (m.keys.growth_shift, 0.03),
                    (m.keys.margin_shift, -0.02),
                    (m.keys.wacc_shift, 0.015),
                    (m.keys.terminal_growth, 0.02),
                    (year("OtherNonOperating", 0), -0.4 * revenue),
                    (year("TaxRate", 2), 0.3),
                    (year("PayoutRate", 1), 0.9),
                    (find("BetaWeight"), 0.4),
                    (find("OfferPremium"), 0.1),
                    (find("TermTurns"), 5.0),
                    (find("Sweep"), 0.6),
                    (find("Amortize"), 0.05),
                    (find("TargetIrr"), 0.12),
                    (find("DealPremium"), 0.45),
                    (find("StockShare"), 0.2),
                    (find("CashUsed"), 5e9),
                    (find("Synergies"), 1e9),
                    (find("WriteUpLife"), 2.5),
                    (find("TargetShift"), if i % 3 == 0 { -1.5 } else { -0.2 }),
                ]);
                std::fs::write(dir.join(format!("{t}.stress.xlsx")), m.to_xlsx(&hard).unwrap()).unwrap();
            });
        }
    });
}
