//! Writes workbooks for `checks/verify.py`: every test company, at its defaults and
//! under a stress that brings losses, a drawn revolver and loss carry-forwards. A few come a
//! third time, with interest on opening balances and other conventions changed, or with every
//! feature of a buyout that is off to begin with. Each has
//! three other test companies as peers and one as a target, kept beside it as JSON. So are
//! its options and simulation, which have no cells. Banks have neither peers nor options.
//! Each is read back at once, and has to come back as it was.
//! Some come once more with another case than Base on show, cases changed by hand and one added.
#[path = "../tests/common/mod.rs"]
mod common;

use tieout_engine::State;
use tieout_models::{Case, Choice, CompanyModel, Defaults, Options, Party, Returned, SheetId};

/// The workbook, and beside it what the model works out outside its cells.
fn save(dir: &std::path::Path, name: &str, m: &CompanyModel, s: &State) {
    save_cases(dir, name, m, &m.cases(s), 0);
}

/// Changes a figure in one case only, as the app does.
fn change(m: &CompanyModel, case: &mut Case, edits: &[(&str, f64)]) {
    for &(key, x) in edits {
        let c = m.model.find(key).unwrap_or_else(|| panic!("no {key}"));
        m.model.set(&mut case.state, &[(c, x)]);
        case.own.insert(c, x);
    }
}

/// Stress on show, changed by hand, and a fifth case that a person added.
fn another(dir: &std::path::Path, t: &str, m: &CompanyModel, s: &State, single: &[(&str, f64)], yearly: &[(&str, f64)]) {
    let mut cases = m.cases(s);
    let year = |k: &str, i: usize| format!("{k}.{}", m.forecast_labels[i]);
    change(m, &mut cases[3], &[(&year("TaxRate", 1), 0.27), ("TerminalGrowth", 0.02)]);
    let mut own = cases[1].clone();
    (own.name, own.about) = ("Turnaround".into(), "Started as a copy of Upside".into());
    change(m, &mut own, single);
    for (i, (k, x)) in yearly.iter().enumerate() {
        change(m, &mut own, &[(&year(k, i), *x)]);
    }
    cases.push(own);
    save_cases(dir, &format!("{t}.cases"), m, &cases, 3);
    if single.len() > 3 {
        save_cases(dir, &format!("{t}.added"), m, &cases, 4);
    }
}

/// A workbook that nobody touched has to be read back as it was, with nothing wrong in it.
fn comes_back(name: &str, m: &CompanyModel, cases: &[Case], live: usize, bytes: &[u8]) {
    let r = Returned::read(bytes).unwrap_or_else(|e| panic!("{name}: {e}"));
    let t = m.take(&r);
    let a = m.audit(&r, &t);
    assert!(t.refused.is_empty() && a.is_sound() && a.limits.is_empty() && a.added.is_empty() && t.live == live, "{name}: {:?} {:?} {:?} {:?} {:?}", t.refused, a.limits, a.rewritten, a.apart, a.added);
    for (x, y) in t.cases.iter().zip(cases) {
        for c in m.model.ids() {
            let (x, y) = (m.model.get(&x.state, c), m.model.get(&y.state, c));
            assert!(x == y || x.is_nan() && y.is_nan() || (x - y).abs() <= 1e-9 * x.abs().max(y.abs()).max(1.0), "{name}: {} was {y} and came back as {x}", m.model.cell(c).key);
        }
    }
}

fn save_cases(dir: &std::path::Path, name: &str, m: &CompanyModel, cases: &[Case], live: usize) {
    let s = &cases[live].state;
    let bytes = m.workbook(cases, live).unwrap();
    comes_back(name, m, cases, live, &bytes);
    std::fs::write(dir.join(format!("{name}.xlsx")), bytes).unwrap();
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
    if matches!(t, "JPM" | "GS") {
        another(dir, t, &m, &base, &[("CapitalShift", 0.005), ("ExitShift", 0.2)], &[("CostRatio", 0.5), ("ProvisionRate", 0.004)]);
    }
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
                if matches!(t, "KO" | "MSFT") {
                    let learned = common::build_with(t, 100.0, &Options { defaults: Defaults::Learned, ..o.clone() });
                    save(dir, &format!("{t}.learned"), &learned, &learned.start);
                }
                if i % 3 == 0 || t == "KO" {
                    // What the tables vary differs by case as well.
                    let single = [("OfferPremium", 0.35), ("TermTurns", 0.6), ("StockShare", 0.8), ("DealPremium", 0.2), ("WaccShift", -0.01), ("Synergies", 5e8)];
                    another(dir, t, &m, &base, &single, &[("PayoutRate", 0.5), ("CapexRate", 0.07), ("DebtRate", 0.05)]);
                }
                if i % 3 == 1 {
                    // Everything a deal leaves out to begin with.
                    let held = &m.sheets.iter().find(|s| s.id == SheetId::Buyout).unwrap().columns;
                    let mut deal = base.clone();
                    m.model.set(&mut deal, &[
                        (find("RolloverShare"), 0.15),
                        (find("OptionPool"), 0.1),
                        (find("TermDiscount"), 0.02),
                        (find("NoteDiscount"), 0.03),
                        (find("PikDiscount"), 0.05),
                        (find("TermInKind"), 0.25),
                        (find("NoteInKind"), 0.5),
                        (find("PikInKind"), 0.6),
                        (find("FeeYears"), 3.5),
                        (find(&format!("RecapTurns.{}", held[2])), 0.5),
                        (find(&format!("RecapTurns.{}", held[4])), 1.0),
                    ]);
                    save(dir, &format!("{t}.deal"), &m, &deal);
                }
                let mut hard = base.clone();
                let year = |k: &str, i: usize| find(&format!("{k}.{}", m.forecast_labels[i]));
                let revenue = m.model.get(&base, find(&format!("Revenue.{}", m.last_actual)));
                m.model.set(&mut hard, &[
                    (m.keys.growth_shift, 0.03),
                    (m.keys.margin_shift, -0.02),
                    (m.keys.wacc_shift, 0.015),
                    (m.keys.terminal_growth, 0.02),
                    (find(&format!("OtherNonOperating.{}", m.rest.as_ref().map_or(&m.forecast_labels[0], |r| &r.left))), -0.4 * revenue),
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
                let unusual = m.model.find(&format!("UnusualCosts.{}", m.last_actual)).expect("the last year is behind the average");
                m.model.set(&mut hard, &[(unusual, 0.02 * revenue)]);
                save(dir, &format!("{t}.stress"), &m, &hard);
                if i % 4 == 0 {
                    m.model.set(&mut hard, &[
                        (find("AverageInterest"), 0.0),
                        (find("LossLimit"), 0.6),
                        (year("CapexFade", 1), 0.7),
                        (find("DistressCapex"), 0.4),
                        (find("InterestLimit"), 0.15),
                        (find("FeeYears"), 2.5),
                        (year("IntegrationTiming", 1), 0.4),
                    ]);
                    save(dir, &format!("{t}.opening"), &m, &hard);
                }
            });
        }
    });
}
