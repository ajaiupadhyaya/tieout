//! Prints the simulation, the real options and the hindcast.

use serde_json::{Value, json};
use tieout_engine::Unit;
use tieout_models::{Choice, Choices, CompanyModel, Errors, Hindcast, SheetId};
use tieout_tui::{Opened, Subject, format};

use crate::{number, say};

fn model(o: &Opened) -> Result<&CompanyModel, String> {
    match &o.subject {
        Subject::Valued(m) => Ok(m),
        Subject::Filings(_, why) => Err(format!("{}: {why}", o.company.name)),
    }
}
fn percent(x: f64) -> String {
    format::alone(Unit::Percent, x)
}
fn print(v: &Value) -> Result<(), String> {
    say(&(serde_json::to_string_pretty(v).unwrap() + "\n"))
}

/// The same seed as in the app, so the same question always has the same answer.
const SEED: u64 = 1;
const MARKS: [f64; 7] = [0.01, 0.05, 0.25, 0.5, 0.75, 0.95, 0.99];

pub fn simulate(o: &Opened, trials: usize, as_json: bool) -> Result<(), String> {
    let m = model(o)?;
    let missing: Vec<String> = m.missing(&m.start).iter().map(|&c| m.model.cell(c).label.clone()).collect();
    let s = m.simulate(&m.start, trials, SEED);
    if s.values.is_empty() {
        return Err(match missing[..] {
            [] => format!("None of {}'s futures has a value", m.name),
            _ => format!("No source gave: {}. Open the app to type it in", missing.join(", ")),
        });
    }
    let price = m.model.get(&m.start, m.keys.price);
    let above = if price.is_finite() { s.above(price) } else { f64::NAN };
    let rows = |sheet: SheetId| {
        let sheet = m.sheets.iter().find(|x| x.id == sheet).unwrap();
        sheet.rows.iter().take(sheet.terms).filter_map(|r| r.cells.first().copied().flatten()).collect::<Vec<_>>()
    };
    if as_json {
        let marks: serde_json::Map<String, Value> = MARKS.iter().map(|&q| (format!("{:.0}", 100.0 * q), number(s.at(q)))).collect();
        let assumptions: serde_json::Map<String, Value> = rows(SheetId::Risk).into_iter().map(|c| (m.model.cell(c).key.clone(), number(m.model.get(&m.start, c)))).collect();
        return print(&json!({
            "company": m.name, "ticker": m.ticker, "data": o.origin, "price_date": m.price_date,
            "trials": s.trials, "seed": SEED, "without_a_value": s.failed, "owners_left_with_nothing": s.worthless,
            "price": number(price), "plan": number(m.model.get(&m.start, m.keys.value)), "chance_above_price": number(above),
            "mean": number(s.mean), "standard_deviation": number(s.sd), "standard_error_of_mean": number(s.error()), "percentiles": marks,
            "drivers": s.drivers.iter().map(|(n, x)| json!({ "name": n, "share": number(*x) })).collect::<Vec<_>>(),
            "assumptions": assumptions, "notes": m.warnings,
        }));
    }
    let dollars = |x| format::alone(Unit::PerShare, x);
    let whole = |n: usize| format::grid(Unit::Shares, n as f64 * 1e6);
    let mut out = format!("{} ({}). {}\n\nVALUE PER SHARE, {} trials\n", m.name, m.ticker, o.origin, whole(s.trials));
    let mut line = |name: &str, v: String| out += &format!("  {name:36}{v:>12}\n");
    for q in MARKS {
        line(&if q == 0.5 { "Median".into() } else { format!("{:.0}th percentile", 100.0 * q).replace("1th", "1st") }, dollars(s.at(q)));
    }
    line("Mean", dollars(s.mean));
    line("Standard deviation", dollars(s.sd));
    line("The plan's own value", dollars(m.model.get(&m.start, m.keys.value)));
    line("Today's price", dollars(price));
    line("Worth more than today's price", percent(above));
    line("Owners left with nothing", percent(s.worthless as f64 / s.values.len() as f64));
    line("Trials without a value, left out", whole(s.failed));
    out += "\nWHAT MOVES IT, share of the spread\n";
    for (n, x) in &s.drivers {
        out += &format!("  {n:36}{:>12}\n", percent(*x));
    }
    out += "\nHOW MUCH EACH CAN VARY\n";
    for c in rows(SheetId::Risk) {
        let cell = m.model.cell(c);
        out += &format!("  {:36}{:>12}\n", cell.label, format::alone(cell.unit, m.model.get(&m.start, c)));
    }
    for w in &m.warnings {
        out += &format!("\nNote: {w}\n");
    }
    say(&out)
}

pub fn choices_json(c: &Choices) -> Value {
    let one = |x: &Choice| json!({ "value": number(x.value), "per_share": number(x.per_share), "best_used_now": x.now });
    json!({
        "years": number(c.years), "business": number(c.business), "expand": one(&c.expand), "close": one(&c.abandon), "either": one(&c.both),
        "project": one(&c.project), "project_started_now": number(c.start_now), "project_value_of_waiting": number(c.waiting),
    })
}

pub fn choices_text(c: &Choices) -> String {
    let mut out = format!("\n{:42}{:>12}{:>12}{:>12}\n", "WHAT EACH CHOICE ADDS", "Value", "A share", "Best now");
    for (name, x, now) in [("Expand", &c.expand, "expand"), ("Close", &c.abandon, "close"), ("Either of the two", &c.both, "act"), ("The new project, counting the wait", &c.project, "start")] {
        let act = if x.value.is_nan() { "n/a" } else if x.now { now } else { "wait" };
        out += &format!("  {name:40}{:>12}{:>12}{act:>12}\n", format::alone(Unit::Money, x.value), format::alone(Unit::PerShare, x.per_share));
    }
    out += &format!("  {:40}{:>12}\n", "The project if started today", format::alone(Unit::Money, c.start_now));
    out + &format!("  {:40}{:>12}\n", "What being able to wait adds to it", format::alone(Unit::Money, c.waiting))
}

pub fn hindcast(o: &Opened, as_json: bool) -> Result<(), String> {
    let m = model(o)?;
    let h = Hindcast::new(&o.company)?;
    if as_json {
        let errors = |e: &Errors| json!({ "median_miss": number(e.typical), "median_miss_of_no_change": number(e.same), "median_lean": number(e.bias), "share_inside_band": number(e.inside), "rolling_median_error": number(e.rolling), "median_width":number(e.width), "median_interval_score_90":number(e.interval_score), "earlier_origins":e.training_count, "latest_three_median_error":number(e.holdout_miss) });
        let horizons: Vec<Value> = h.horizons.iter().map(|x| json!({ "years_ahead": x.ahead, "tests": x.count, "revenue": errors(&x.revenue), "margin": errors(&x.margin) })).collect();
        let trio = |t: &tieout_models::Trio| json!({ "forecast": number(t.forecast), "no_change": number(t.same), "rolling":number(t.rolling), "actual": number(t.actual), "band": [number(t.band.0), number(t.band.1)] });
        let points: Vec<Value> = h
            .vintages
            .iter()
            .flat_map(|v| v.points.iter().map(move |p| (v, p)))
            .map(|(v, p)| json!({ "from": p.from, "filed": v.filed, "year": p.year, "years_ahead": p.ahead, "revenue": trio(&p.revenue), "margin": trio(&p.margin) }))
            .collect();
        return print(&json!({
            "company": o.company.name, "ticker": m.ticker, "data": o.origin, "margin": h.profit, "horizons": horizons, "forecasts": points,
            "reports_not_used": h.skipped, "note": "This measures error. It is not a trading signal.",
        }));
    }
    let mut out = format!("{}. {}\nDefault forecasts made from each past annual report, against what was later reported.\n", o.company.name, o.origin);
    for (name, share) in [("Revenue", true), (h.profit, false)] {
        out += &format!("\n{:16}{:>12}{:>12}{:>12}{:>12}{:>8}\n", name.to_uppercase(), "Miss", "No change", "Lean", "In band", "Tests");
        for x in &h.horizons {
            let e = if share { &x.revenue } else { &x.margin };
            let points = |v: f64| if share { percent(v) } else { format!("{:.1} pt", 100.0 * v) };
            let lean = if share { format::change(Unit::Percent, e.bias) } else { format::change(Unit::Percent, e.bias).replace('%', " pt") };
            let ahead = format!("  {} {}", x.ahead, if x.ahead == 1 { "year" } else { "years" });
            out += &format!("{ahead:16}{:>12}{:>12}{lean:>12}{:>12}{:>8}\n", points(e.typical), points(e.same), format!("{:.0}%", 100.0 * e.inside), x.count);
        }
    }
    out += "\nMiss: half the forecasts were further off than this. No change: the same for a guess that nothing changes.\n\
            Lean: above zero, plans were mostly too high. In band: results between the simulated 5% and 95% marks; 90% would be right.\n\
            Forecasts made a year apart overlap, so these are fewer independent tests than they look.\n\
            This measures error. It is not a trading signal.\n";
    if h.skipped > 0 {
        out += &format!("\nNote: {} past reports could not be used\n", h.skipped);
    }
    say(&out)
}
