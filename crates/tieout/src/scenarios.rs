//! Scenario overlays operate on named inputs in engine units. Never silently roll a year forward.
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashSet;
use tieout_engine::{Kind, State};
use tieout_models::{Case, CompanyModel};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    version: u32,
    ticker: String,
    #[serde(default)]
    active: Option<String>,
    edits: Vec<Edit>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Edit {
    case: String,
    key: String,
    prior: Option<f64>,
    value: f64,
    reason: String,
    date: chrono::NaiveDate,
}

pub fn apply(m: &CompanyModel, path: Option<&str>) -> Result<(Vec<Case>, usize), String> {
    let mut base = m.start.clone();
    let Some(path) = path else { return Ok((m.cases(&base), 0)) };
    let spec: File = serde_json::from_slice(&std::fs::read(path).map_err(|e| format!("{path}: {e}"))?).map_err(|e| format!("{path}: {e}"))?;
    if spec.version != 1 || spec.ticker != m.ticker {
        return Err(format!("Expected version 1 and ticker {}", m.ticker));
    }
    let mut seen = HashSet::new();
    let mut updates = vec![];
    let mut dropped = vec![];
    for e in &spec.edits {
        let Some(id) = m.model.find(&e.key) else {
            dropped.push(e.key.clone());
            continue;
        };
        let c = m.model.cell(id);
        if !seen.insert((&e.case, id)) || e.reason.trim().is_empty() || c.kind != Kind::Input || !tieout_models::allowed(&e.key, c.unit, e.value) {
            return Err(format!("Duplicate, undocumented, protected or out-of-range edit to {} in {}", e.key, e.case));
        }
        if e.case == "Base" {
            updates.push((id, e.value));
        }
    }
    if !dropped.is_empty() {
        return Err(format!("Dropped keys need remapping before refresh: {}", dropped.join(", ")));
    }
    m.model.set(&mut base, &updates);
    let mut cases = m.cases(&base);
    if spec.edits.iter().any(|e| e.case == "Analyst") {
        let mut analyst = cases[0].clone();
        analyst.name = "Analyst".into();
        analyst.about = "Documented adjustments to Base".into();
        cases.push(analyst);
    }
    for e in spec.edits {
        let case = cases.iter_mut().find(|c| c.name == e.case).ok_or_else(|| format!("Unknown case {}", e.case))?;
        let id = m.model.find(&e.key).unwrap();
        let old = m.model.get(if case.name == "Base" { &m.start } else { &case.state }, id);
        if e.prior.is_none_or(|x| (x - old).abs() > 1e-10 * x.abs().max(1.)) && old.is_finite() {
            eprintln!("Changed default {} {}: {:?} → {old}", case.name, e.key, e.prior);
        } else if e.prior.is_some() && !old.is_finite() {
            eprintln!("Lost default {} {}", case.name, e.key);
        }
        case.about.push_str(&format!(". {} {} = {} ({})", e.date, e.key, e.value, e.reason));
        if case.name != "Base" {
            case.own.insert(id, e.value);
            m.model.set(&mut case.state, &[(id, e.value)]);
        }
    }
    let name = spec.active.as_deref().unwrap_or("Base");
    let live = cases.iter().position(|c| c.name == name).ok_or_else(|| format!("Unknown active case {name}"))?;
    Ok((cases, live))
}

pub fn controls(m: &CompanyModel, s: &State) -> Value {
    let by_year = |key: &str| {
        let mut points = m
            .model
            .ids()
            .filter_map(|c| {
                let p = m.model.cell(c).key.strip_prefix(key)?.strip_prefix('.')?;
                Some((p, m.model.get(s, c)))
            })
            .collect::<Vec<_>>();
        points.sort_by_key(|p| p.0);
        let first = points.iter().find(|p| if key == "FundingGap" { p.1 > 0. } else { p.1 < 0. }).map(|p| p.0);
        let worst = points.iter().map(|p| p.1).filter(|v| v.is_finite()).reduce(if key == "FundingGap" { f64::max } else { f64::min });
        json!({"first_breach":first,"worst":worst,"tested":points.iter().filter(|p|p.1.is_finite()).count(),"periods":points.len()})
    };
    let issues = m
        .model
        .ids()
        .filter(|&c| {
            let cell = m.model.cell(c);
            let val = m.model.get(s, c);
            match cell.key.split('.').next().unwrap() {
                "OperatingViolation" | "TerminalTaxError" | "TimingError" | "NoFilingEvidence" | "FilingFailures" => !val.is_finite() || val.abs() > 1e-8,
                "BalanceCheck" | "BuyoutCheck" | "PfCheck" => !val.is_finite() || val.abs() > 3e6,
                _ => cell.kind == Kind::Input && val.is_finite() && !tieout_models::allowed(&cell.key, cell.unit, val),
            }
        })
        .map(|c| m.model.cell(c).key.clone())
        .collect::<Vec<_>>();
    json!({"leverage":by_year("LeverageRoom"),"coverage":by_year("CoverageRoom"),"funding":by_year("FundingGap"),"violations":issues,"solver_errors":m.model.loop_errors(s).len()})
}

pub fn print(m: &CompanyModel, path: Option<&str>, json: bool) -> Result<(), String> {
    let (cases, active) = apply(m, path)?;
    let mut csv = String::from(
        "Ticker,AsOf,Case,Active,Price,Value,ExitValue,OpenSalesUSD,OpenMargin,IRR,MaxPrice,FirstLeverageBreach,WorstLeverageRoom,FirstCoverageBreach,WorstCoverageRoom,PeakFundingGapUSD\n",
    );
    let mut all = vec![];
    for (i, c) in cases.iter().enumerate() {
        let get = |key: &str| m.model.find(key).map(|id| m.model.get(&c.state, id)).filter(|v| v.is_finite());
        let y = &m.forecast_labels[0];
        let checks = controls(m, &c.state);
        let metrics = json!([
            get("Price"),
            get("ValuePerShare"),
            get("ExitValue"),
            get(&format!("OpenSales.{y}")),
            get(&format!("OpenMargin.{y}")),
            get("SponsorIrr"),
            get("MaxPrice"),
            checks["leverage"]["first_breach"],
            checks["leverage"]["worst"],
            checks["coverage"]["first_breach"],
            checks["coverage"]["worst"],
            checks["funding"]["worst"]
        ]);
        let line = metrics
            .as_array()
            .unwrap()
            .iter()
            .map(|x| match x {
                Value::Null => String::new(),
                Value::String(x) => x.clone(),
                _ => x.to_string(),
            })
            .collect::<Vec<_>>()
            .join(",");
        csv.push_str(&format!("{},{},{},{},{}\n", m.ticker, m.price_date, c.name, i == active, line));
        all.push(json!({"case":c.name,"active":i==active,"reason":c.about,"controls":checks,"value":get("ValuePerShare"),"exit":get("ExitValue"),"irr":get("SponsorIrr"),"max_price":get("MaxPrice"),"outputs":m.model.ids().map(|id|(m.model.cell(id).key.clone(),super::number(m.model.get(&c.state,id)))).collect::<serde_json::Map<_,_>>() }));
    }
    if json { super::say(&(serde_json::to_string_pretty(&all).unwrap() + "\n")) } else { super::say(&csv) }
}
