//! Writes workbooks for `checks/verify.py`: every test company, at its defaults and
//! under a stress that brings losses, a drawn revolver and loss carry-forwards.
#[path = "../tests/common/mod.rs"]
mod common;

fn main() {
    let dir = std::path::PathBuf::from(std::env::args().nth(1).expect("give a folder to write to"));
    std::fs::create_dir_all(&dir).unwrap();
    std::thread::scope(|s| {
        for t in common::INDUSTRIAL {
            let dir = &dir;
            s.spawn(move || {
                let m = common::build(t, 100.0);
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
                ]);
                std::fs::write(dir.join(format!("{t}.stress.xlsx")), m.to_xlsx(&hard).unwrap()).unwrap();
            });
        }
    });
}
