//! Writes workbooks for `checks/verify.py`: every test company, at its defaults and
//! under a stress that brings losses, a drawn revolver and loss carry-forwards. Each has
//! three other test companies as peers and one as a target, kept beside it as JSON. So are
//! its options and simulation, which have no cells. Banks have neither peers nor options.
#[path = "../tests/common/mod.rs"]
mod common;

use tieout_engine::State;
use tieout_models::{Choice, CompanyModel, Options, Party};

/// The workbook, and beside it what the model works out outside its cells.
fn save(dir: &std::path::Path, name: &str, m: &CompanyModel, s: &State) {
    std::fs::write(dir.join(format!("{name}.xlsx")), m.to_xlsx(s).unwrap()).unwrap();
    let sim = m.simulate(s, 50_000, 7);
    let trials: Vec<_> = (0..5)
        .map(|i| {
            let edits = m.scenario(s, 7, i);
            let mut t = s.clone();
            m.model.set(&mut t, &edits);
            let edits: serde_json::Map<_, _> = edits.into_iter().map(|(c, x)| (m.model.cell(c).key.clone(), x.into())).collect();
            serde_json::json!({ "edits": edits, "value": m.model.get(&t, m.keys.value) })
        })
        .collect();
    let draws: Vec<Vec<f64>> = (0..4_000).map(|i| m.scenario(s, 7, i).into_iter().map(|x| x.1).collect()).collect();
    let choice = |c: &Choice| serde_json::json!([c.value, c.per_share, c.now]);
    let options = m.options(s).map(|c| serde_json::json!({ "expand": choice(&c.expand), "close": choice(&c.abandon), "both": choice(&c.both), "project": choice(&c.project), "waiting": c.waiting }));
    let about = serde_json::json!({
        "Last annual report": m.last_actual, "Fiscal year end": m.year_end, "Starting balance sheet": m.balance.0, "Starting balance sheet date": m.balance.1,
        "Price date": m.price_date, "Forecast years": m.forecast_labels.join(" "),
    });
    let extra = serde_json::json!({ "about": about, "trials": trials, "draws": draws, "options": options, "simulation": { "mean": sim.mean, "sd": sim.sd, "error": sim.error(), "failed": sim.failed as f64 / sim.trials as f64 } });
    std::fs::write(dir.join(format!("{name}.json")), extra.to_string()).unwrap();
}

fn bank(dir: &std::path::Path, t: &str) {
    let m = common::build(t, 100.0);
    let find = |k: &str| m.model.find(k).unwrap();
    let mut base = m.start.clone();
    if m.model.get(&base, find("PreferredBook")).is_nan() {
        m.model.set(&mut base, &[(find("PreferredBook"), 5e9)]);
    }
    save(dir, &format!("{t}.base"), &m, &base);
    let mut hard = base.clone();
    let year = |k: &str, i: usize| find(&format!("{k}.{}", m.forecast_labels[i]));
    m.model.set(&mut hard, &[
        (m.keys.growth_shift, 0.02),
        (m.keys.margin_shift, -0.04),
        (m.keys.wacc_shift, 0.01),
        (find("CapitalShift"), 0.01),
        (find("NewReturnSpread"), 0.02),
        (find("ReturnKept"), 0.4),
        (find("ExitShift"), -0.3),
        (find("DividendsPaid"), 2e9),
        (year("ProvisionRate", 1), 0.06),
        (year("GrowthShock", 2), -0.08),
        (year("MarginShock", 3), 0.02),
    ]);
    save(dir, &format!("{t}.stress"), &m, &hard);
}

fn main() {
    let dir = std::path::PathBuf::from(std::env::args().nth(1).expect("give a folder to write to"));
    std::fs::create_dir_all(&dir).unwrap();
    let all = common::INDUSTRIAL;
    let parties: Vec<Party> = std::thread::scope(|s| {
        let jobs: Vec<_> = all.map(|t| s.spawn(move || Party::from_model(&common::build(t, 80.0)))).into_iter().collect();
        jobs.into_iter().map(|j| j.join().unwrap()).collect()
    });
    std::thread::scope(|s| {
        for t in common::BANKS {
            let dir = &dir;
            s.spawn(move || bank(dir, t));
        }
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
                    // No value until someone types the debt. That workbook has to be right too.
                    save(dir, &format!("{t}.missing"), &m, &base);
                    m.model.set(&mut base, &[(find("Debt"), 150e9)]);
                }
                save(dir, &format!("{t}.base"), &m, &base);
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
                    (year("GrowthShock", 1), -0.06),
                    (year("MarginShock", 3), 0.015),
                    (find("TargetLeverage"), 2.5),
                    (find("DownsideRevenue"), 0.35),
                    (find("DownsideMargin"), 0.2),
                    (find("DownsideYears"), 2.0),
                    (find("DistressMultiple"), 3.0),
                    (find("SecuredDebt"), 5e9),
                    (find("ExpandPrice"), 0.7),
                    (find("OptionYears"), 8.0),
                    (find("ProjectReturn"), 0.11),
                    (find("RiskLink"), -0.6),
                    (find("RiskKeep"), 0.7),
                    (find("TargetShift"), if i % 3 == 0 { -1.5 } else { -0.2 }),
                ]);
                save(dir, &format!("{t}.stress"), &m, &hard);
            });
        }
    });
}
