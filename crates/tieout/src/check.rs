//! What a person changed in an exported workbook: said, checked and carried into a new one.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use tieout_engine::Unit;
use tieout_models::{Audit, Change, Refusal};
use tieout_tui::format;

use crate::load::{Library, Reopened};
use crate::{free, in_words, number, save, say, usual_name};

/// Lines shown of any one kind. The rest are counted.
const SHOWN: usize = 12;

fn reopen(library: &Library, path: &Path) -> Result<Reopened, String> {
    library.reopen(path).map_err(|e| in_words("this company", e))
}

/// A figure of the workbook, which holds money and shares in millions.
fn figure(unit: Option<Unit>, x: f64) -> String {
    match unit {
        _ if x.is_nan() => "an error".into(),
        Some(u @ (Unit::Money | Unit::Shares)) => format::alone(u, x * 1e6),
        Some(u) => format::alone(u, x),
        None => format!("{x}"),
    }
}

/// Both figures as they are usually shown or, if they then look the same, with all their digits.
fn apart(unit: Option<Unit>, a: f64, b: f64) -> (String, String) {
    let (x, y) = (figure(unit, a), figure(unit, b));
    if x == y { (format!("{a}"), format!("{b}")) } else { (x, y) }
}

fn kept(c: &Change) -> String {
    let show = |x: f64| if x.is_nan() { "none".to_string() } else { format::alone(c.unit, x) };
    let (mut was, mut now) = (show(c.was), show(c.now));
    if was == now {
        (was, now) = (c.was.to_string(), c.now.to_string());
    }
    let case = c.case.as_ref().map_or(String::new(), |n| format!(" ({n})"));
    let mut out = format!("  {}{case}: {now}, was {was}", c.label);
    if show(c.ours) != show(c.was) {
        out += &format!(". Tieout would now use {}", show(c.ours));
    }
    if c.formula {
        out += ". Typed as a formula: only its result is kept";
    }
    out + "\n"
}

fn refused(r: &Refusal) -> String {
    format!("  {}, {}, holds {}: {}\n", r.label, r.at, r.holds, r.why)
}

/// A heading and its lines, if there are any.
fn part(title: &str, lines: Vec<String>) -> String {
    if lines.is_empty() {
        return String::new();
    }
    let more = lines.len().saturating_sub(SHOWN);
    let mut out = format!("\n{title}\n{}", lines[..lines.len() - more].concat());
    if more > 0 {
        out += &format!("  and {more} more. All are in the output of --json\n");
    }
    out
}

/// Changes that were not taken, but for the formulas that the audit lists with what they were.
fn left_out<'a>(r: &'a Reopened, a: &'a Audit) -> Vec<&'a Refusal> {
    r.taken.refused.iter().filter(|x| !a.rewritten.iter().any(|w| w.at == x.at)).chain(&a.settings).collect()
}

fn report(r: &Reopened, a: &Audit) -> String {
    let m = &r.model;
    let mut out = String::new();
    // Not cut short: these are what the reader came for.
    if !r.taken.kept.is_empty() {
        out += &format!("\nCHANGES THAT ARE KEPT\n{}", r.taken.kept.iter().map(kept).collect::<String>());
    }
    let left = left_out(r, a);
    if !left.is_empty() {
        out += &format!("\nCHANGES THAT ARE NOT KEPT\n{}", left.into_iter().map(refused).collect::<String>());
    }
    let row = |b: bool| if b { ". Its row no longer copies across" } else { "" };
    out += &part("FORMULAS THAT ARE NOT AS TIEOUT WROTE THEM", a.rewritten.iter().map(|x| format!("  {}, {}: {}, was {}{}\n", x.label, x.at, x.now, x.was, row(x.breaks_row))).collect());
    let mut lines: Vec<String> = a.apart.iter().map(|x| { let (w, e) = apart(x.unit, x.workbook, x.engine); format!("  {}, {}: {w} in the workbook, {e} from the engine\n", x.label, x.at) }).collect();
    if a.follow > 0 {
        lines.push(match a.apart.len() {
            0 => format!("  {} follow from the formulas above\n", a.follow),
            _ => format!("  and {} more that follow from what is listed here\n", a.follow),
        });
    }
    out += &part("FIGURES THE ENGINE DOES NOT AGREE WITH", lines);
    out += &part("CHECKS THAT FAIL IN THE WORKBOOK ONLY", a.asks.iter().filter(|x| !x.engine).map(|x| format!("  {}, {}\n", x.label, x.at)).collect());
    out += &part("CHECKS THAT ASK FOR A LOOK", a.asks.iter().filter(|x| x.engine).map(|x| format!("  {}, {}\n", x.label, x.at)).collect());
    out += &part("ADDED BY HAND, AND NOT CARRIED INTO A NEW WORKBOOK", a.added.iter().map(|(t, n)| format!("  {n} cell{} on {t}\n", if *n == 1 { "" } else { "s" })).collect());
    if out.is_empty() {
        out += "\nNothing was changed, and every figure agrees with the engine.\n";
    }
    let get = |c| m.model.get(&r.taken.cases[r.taken.live].state, c);
    out += &format!("\n{} case, {}: {} a share.\n", r.taken.cases[r.taken.live].name, r.opened.origin, format::alone(Unit::PerShare, get(m.keys.value)));
    for w in r.failed.iter().chain(&a.limits) {
        out += &format!("\nNote: {w}\n");
    }
    out
}

fn is_sound(r: &Reopened, a: &Audit) -> bool {
    r.taken.refused.is_empty() && a.is_sound()
}

fn as_json(r: &Reopened, a: &Audit) -> Value {
    let refusal = |x: &Refusal| json!({ "label": x.label, "cell": x.at, "holds": x.holds, "why": x.why });
    json!({
        "company": r.model.name, "ticker": r.model.ticker, "data": r.opened.origin, "sound": is_sound(r, a),
        "case": r.taken.cases[r.taken.live].name, "value_per_share": number(r.model.model.get(&r.taken.cases[r.taken.live].state, r.model.keys.value)),
        "kept": r.taken.kept.iter().map(|c| json!({ "key": c.key, "label": c.label, "case": c.case, "was": number(c.was), "now": number(c.now), "tieout_would_use": number(c.ours), "typed_as_formula": c.formula })).collect::<Vec<_>>(),
        "not_kept": left_out(r, a).into_iter().map(refusal).collect::<Vec<_>>(),
        "formulas": a.rewritten.iter().map(|x| json!({ "label": x.label, "cell": x.at, "was": x.was, "now": x.now, "breaks_row": x.breaks_row })).collect::<Vec<_>>(),
        "disagree": a.apart.iter().map(|x| json!({ "label": x.label, "cell": x.at, "workbook": number(x.workbook), "engine": number(x.engine) })).collect::<Vec<_>>(),
        "disagree_because_of_these": a.follow,
        "checks": a.asks.iter().map(|x| json!({ "check": x.label, "cell": x.at, "engine_agrees": x.engine })).collect::<Vec<_>>(),
        "added": a.added.iter().map(|(t, n)| json!({ "tab": t, "cells": n })).collect::<Vec<_>>(),
        "not_compared": a.limits, "not_read": r.failed,
    })
}

/// Says what was changed and what is wrong. Returns whether all of it is sound.
pub fn check(library: &Library, path: &Path, json: bool) -> Result<bool, String> {
    let r = reopen(library, path)?;
    let a = r.model.audit(&r.returned, &r.taken);
    if json {
        say(&(serde_json::to_string_pretty(&as_json(&r, &a)).unwrap() + "\n"))?;
    } else {
        say(&format!("{} ({}), from {}\n{}", r.model.name, r.model.ticker, path.display(), report(&r, &a)))?;
    }
    Ok(is_sound(&r, &a))
}

/// Writes a new workbook from the data as it is now, with every change that can be kept.
pub fn refresh(library: &Library, path: &Path, new: Option<PathBuf>) -> Result<(), String> {
    let again = format!("tieout refresh {} NEW", path.display());
    if let Some(new) = &new {
        free(new, &again)?;
    }
    let r = reopen(library, path)?;
    let new = new.unwrap_or_else(|| usual_name(&r.model));
    free(&new, &again)?;
    let a = r.model.audit(&r.returned, &r.taken);
    let bytes = r.model.workbook(&r.taken.cases, r.taken.live).map_err(|e| e.to_string())?;
    save(&new, &bytes, &again)?;
    say(&format!("Saved {}\n{}", new.display(), report(&r, &a)))
}
