//! `tieout`: the terminal app, and the same models from the command line.

mod check;
mod depth;
mod index;
mod load;

use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use load::Library;
use serde_json::{Value, json};
use tieout_data::{How, Line, TieStatus};
use tieout_engine::{Kind, Unit};
use tieout_models::{Answer, Area, CompanyModel, Defaults, Options, Outcome, SheetId, Style};
use tieout_tui::{App, Failure, Opened, Settings, Source, Subject, Theme, format};

const HELP: &str = "\
Tieout: company models that trace every figure to its filing.

  tieout [TICKER]                  open the app
  tieout statements TICKER         print the filed statements
  tieout dcf TICKER                print the valuation
  tieout comps TICKER [PEERS...]   compare with peers, its own industry's if none are given
  tieout lbo TICKER                print the leveraged buyout
  tieout merger BUYER [TARGET]     print what buying another company does to earnings
  tieout range TICKER              print every method's value side by side
  tieout credit TICKER             print its rating, debt capacity, a downturn and a failure
  tieout simulate TICKER [TRIALS]  print the spread of values over random futures
  tieout options TICKER            print what being able to expand, close or wait is worth
  tieout hindcast TICKER           print how far default forecasts made from past reports missed
  tieout export TICKER [FILE [TARGET]]
                                   write an Excel workbook with live formulas, with a merger if there is a target
  tieout check FILE                print what was changed in an exported workbook, and what is wrong with it
  tieout refresh FILE [NEW]        write a new workbook from today's data, with the changes made in FILE
  tieout FILE                      open the app with the cases of an exported workbook
  tieout contact [NAME EMAIL]      show or set how you introduce yourself to SEC
  tieout contact --forget          delete it

  --json        print machine-readable output (all that print)
  --learned     set growth and margins from what followed similar reports of about 1,500 companies
  --offline     use only the cache and the seven companies that ship with the app
  --no-motion   no animation

A TICKER can also be an SEC company number, such as 21344.
FILE is an Excel workbook that tieout wrote. It is never changed. The check ends with status 1 if
something in it is wrong or was not kept.
Models show what assumptions imply. They are not investment advice.
";

fn main() -> ExitCode {
    let mut words = vec![];
    let (mut json, mut offline, mut motion, mut forget) = (false, false, std::env::var_os("NO_MOTION").is_none(), false);
    let mut defaults = Defaults::Averages;
    for a in std::env::args().skip(1) {
        match a.as_str() {
            "--json" => json = true,
            "--learned" => defaults = Defaults::Learned,
            "--offline" => offline = true,
            "--no-motion" => motion = false,
            "--forget" => forget = true,
            "-h" | "--help" | "help" => {
                print!("{HELP}");
                return ExitCode::SUCCESS;
            }
            "-V" | "--version" => {
                println!("tieout {}", env!("CARGO_PKG_VERSION"));
                return ExitCode::SUCCESS;
            }
            _ if a.starts_with("--") => return fail(&format!("There is no option {a}. Try tieout --help")),
            _ => words.push(a),
        }
    }
    let library = Library::new(Library::default_home(), offline).with(defaults);
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let result = match words[..] {
        ["statements", t] => open(&library, t).and_then(|o| statements(&o, json)),
        ["dcf", t] => open(&library, t).and_then(|o| dcf(&o, json)),
        ["export", t] => open(&library, t).and_then(|o| export(&library, &o, None, None)),
        ["export", t, file] => open(&library, t).and_then(|o| export(&library, &o, Some(file.into()), None)),
        ["export", t, file, target] => open(&library, t).and_then(|o| export(&library, &o, Some(file.into()), Some(target))),
        ["check", file] => match check::check(&library, file.as_ref(), json) {
            Ok(true) => Ok(()),
            Ok(false) => return ExitCode::FAILURE,
            Err(e) => Err(e),
        },
        ["refresh", file] => check::refresh(&library, file.as_ref(), None),
        ["refresh", file, new] => check::refresh(&library, file.as_ref(), Some(new.into())),
        ["check" | "refresh"] => Err(format!("Which workbook? For example: tieout {} KO-2026-12-23.xlsx", words[0])),
        ["comps", t, ref peers @ ..] => open(&library, t).and_then(|o| deal(&library, o, SheetId::Peers, peers, json)),
        ["lbo", t] => open(&library, t).and_then(|o| deal(&library, o, SheetId::Buyout, &[], json)),
        ["merger", t] => open(&library, t).and_then(|o| deal(&library, o, SheetId::Merger, &[], json)),
        ["merger", t, target] => open(&library, t).and_then(|o| deal(&library, o, SheetId::Merger, &[target], json)),
        ["range", t] => open(&library, t).and_then(|o| deal(&library, o, SheetId::Range, &[], json)),
        ["credit", t] => open(&library, t).and_then(|o| deal(&library, o, SheetId::Credit, &[], json)),
        ["options", t] => open(&library, t).and_then(|o| deal(&library, o, SheetId::Options, &[], json)),
        ["simulate", t] => open(&library, t).and_then(|o| depth::simulate(&o, 100_000, json)),
        ["simulate", t, n] => match n.replace([',', '_'], "").parse() {
            Ok(n @ 100..=10_000_000) => open(&library, t).and_then(|o| depth::simulate(&o, n, json)),
            _ => Err(format!("{n} is not a number of trials from 100 to 10,000,000")),
        },
        ["hindcast", t] => open(&library, t).and_then(|o| depth::hindcast(&o, json)),
        ["statements" | "dcf" | "export" | "comps" | "lbo" | "merger" | "range" | "credit" | "simulate" | "options" | "hindcast"] => Err(format!("Which company? For example: tieout {} KO", words[0])),
        ["contact", ref rest @ ..] => contact(&library, rest, forget),
        [] | [_] => app(library, words.first().copied(), motion),
        _ => Err("That is more than one company. Try tieout --help".into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => fail(&e),
    }
}

fn fail(e: &str) -> ExitCode {
    eprintln!("tieout: {e}");
    ExitCode::FAILURE
}

/// Prints, and treats a closed pipe (`| head`) as a normal end.
fn say(text: &str) -> Result<(), String> {
    match std::io::stdout().lock().write_all(text.as_bytes()) {
        Err(e) if e.kind() != std::io::ErrorKind::BrokenPipe => Err(e.to_string()),
        _ => Ok(()),
    }
}

fn open(library: &Library, ticker: &str) -> Result<Opened, String> {
    library.load(ticker).map_err(|e| in_words(ticker, e))
}

fn in_words(ticker: &str, e: Failure) -> String {
    match e {
        Failure::Other(e) => e,
        Failure::NeedsContact => format!(
            "To look up {ticker}, SEC asks who is calling. Run: tieout contact \"Your Name you@example.com\"\n\
             It is kept on this computer and sent only to sec.gov. An SEC company number works without it."
        ),
    }
}

fn app(library: Library, ticker: Option<&str>, motion: bool) -> Result<(), String> {
    if !std::io::stdout().is_terminal() || !std::io::stdin().is_terminal() {
        return Err("The app needs a terminal. For output in a pipe, use tieout dcf TICKER --json".into());
    }
    let export_dir = std::env::current_dir().map_err(|e| e.to_string())?;
    let mut app = App::new(Arc::new(library), Settings { motion, theme: Theme::detect(), export_dir });
    if let Some(t) = ticker {
        app.open(&if load::is_workbook(t) { t.to_string() } else { t.to_uppercase() });
    }
    tieout_tui::run(app).map_err(|e| e.to_string())
}

fn contact(library: &Library, rest: &[&str], forget: bool) -> Result<(), String> {
    if forget {
        library.forget_contact().map_err(|e| e.to_string())?;
        return say("Deleted. Ticker lookups will ask again.\n");
    }
    if rest.is_empty() {
        let state = if library.has_contact() { "A contact is saved" } else { "No contact is saved" };
        return say(&format!("{state}. It lives in {} and is sent only to sec.gov.\n", library.home().join("contact.txt").display()));
    }
    library.set_contact(&rest.join(" "))?;
    say("Saved on this computer. It is sent only to sec.gov.\n")
}

fn number(x: f64) -> Value {
    // JSON has no way to say “error”, so an error is null.
    if x.is_finite() { json!(x) } else { Value::Null }
}

fn statements(o: &Opened, as_json: bool) -> Result<(), String> {
    let (s, b) = (&o.statements, o.subject.book());
    if as_json {
        let columns: Vec<_> = s.columns().collect();
        let lines: Vec<Value> = Line::ALL
            .iter()
            .filter(|&&l| columns.iter().any(|&c| s.get(l, c).is_some()))
            .map(|&l| {
                let values: Vec<Value> = columns
                    .iter()
                    .map(|&c| match s.get(l, c) {
                        None => Value::Null,
                        Some(x) => json!({
                            "value": x.value,
                            "how": match &x.how {
                                How::Reported => "reported".to_string(),
                                How::Alternate => "alternate tag".into(),
                                How::Derived(d) => format!("derived: {d}"),
                                How::Remainder => "remainder".into(),
                            },
                            "facts": x.facts.iter().map(|f| json!({ "tag": *f.tag, "form": *f.form, "accession": *f.accn, "filed": f.filed })).collect::<Vec<_>>(),
                        }),
                    })
                    .collect();
                json!({ "key": l.key(), "label": l.label(), "values": values })
            })
            .collect();
        let columns: Vec<Value> = columns
            .iter()
            .map(|&c| {
                let k = s.column(c);
                let ties: Vec<Value> = s
                    .ties(c)
                    .iter()
                    .map(|t| {
                        let status = match t.status {
                            TieStatus::Tied => "tied",
                            TieStatus::Broken => "broken",
                            TieStatus::Untestable(_) => "not testable",
                        };
                        json!({ "check": format!("{:?}", t.kind), "status": status, "gap": t.gap })
                    })
                    .collect();
                json!({ "label": k.label, "start": k.start, "end": k.end, "tied": s.is_tied(c), "mapped": s.mapped(c), "checks": ties })
            })
            .collect();
        return say(&(serde_json::to_string_pretty(&json!({ "company": b.name, "ticker": b.ticker, "data": o.origin, "columns": columns, "lines": lines })).unwrap() + "\n"));
    }
    let sheet = &b.sheets[0];
    let mut out = format!("{} ({}), US$ millions. {}\n\n{:40}", b.name, b.ticker, o.origin, "");
    for c in &sheet.columns {
        out += &format!("{c:>11}");
    }
    out.push('\n');
    for r in &sheet.rows {
        if r.style == Style::Heading {
            out += &format!("\n{}\n", r.label.to_uppercase());
            continue;
        }
        out += &format!("{:40}", r.label.chars().take(39).collect::<String>());
        for c in &r.cells {
            let v = c.map_or("·".into(), |c| format::grid(b.model.cell(c).unit, b.model.get(&b.start, c)));
            out += &format!("{v:>11}");
        }
        out.push('\n');
    }
    out += &format!("\n{:40}", "Checks that tie");
    for c in s.columns() {
        let t = s.ties(c);
        let n = |x: fn(&TieStatus) -> bool| t.iter().filter(|t| x(&t.status)).count();
        let (tied, broken) = (n(|x| *x == TieStatus::Tied), n(|x| *x == TieStatus::Broken));
        out += &format!("{:>11}", format!("{tied}/{}", tied + broken));
    }
    say(&(out + "\n"))
}

fn dcf(o: &Opened, as_json: bool) -> Result<(), String> {
    let m = match &o.subject {
        Subject::Valued(m) => m,
        Subject::Filings(_, why) => return Err(format!("{}: {why}", o.company.name)),
    };
    let (s, k) = (&m.start, &m.keys);
    let get = |c| m.model.get(s, c);
    let missing: Vec<String> = m.missing(s).iter().map(|&c| m.model.cell(c).label.clone()).collect();
    if as_json {
        let implied = m.implied(s);
        let cells = |want: fn(Kind) -> bool| -> serde_json::Map<String, Value> {
            m.model.ids().map(|c| (m.model.cell(c), c)).filter(|(c, _)| want(c.kind)).map(|(c, id)| (c.key.clone(), number(get(id)))).collect()
        };
        let v = json!({
            "company": m.name, "ticker": m.ticker, "data": o.origin, "price_date": m.price_date,
            "value_per_share": number(get(k.value)), "price": number(get(k.price)), "value_over_price": number(get(k.upside)),
            "value_per_share_exit_multiple": number(get(k.exit_value)), "cost_of_capital": number(get(k.wacc)), "enterprise_value": number(get(k.enterprise)),
            "price_implies": { "extra_growth_every_year": implied.growth.possible(), "extra_margin_every_year": implied.margin.possible(),
                "outside_operating_bounds": matches!(implied.growth, Answer::Outside(_)) || matches!(implied.margin, Answer::Outside(_)) },
            "missing": missing, "checks": checks(m), "notes": m.warnings,
            "assumptions": cells(|k| k == Kind::Input), "calculated": cells(|k| k == Kind::Formula),
        });
        return say(&(serde_json::to_string_pretty(&v).unwrap() + "\n"));
    }
    let mut out = format!("{} ({}). {}\n", m.name, m.ticker, o.origin);
    for sheet in m.sheets.iter().filter(|s| matches!(s.id, SheetId::Capital | SheetId::Value)) {
        for r in &sheet.rows {
            match r.cells.first() {
                None => out += &format!("\n{}\n", r.label.to_uppercase()),
                Some(Some(c)) => out += &format!("  {:44}{:>12}\n", r.label, format::alone(m.model.cell(*c).unit, get(*c))),
                Some(None) => {}
            }
        }
    }
    out += &questions(m);
    if !missing.is_empty() {
        out += &format!("\nNo source gave: {}. Open the app to type it in.\n", missing.join(", "));
    }
    for w in &m.warnings {
        out += &format!("\nNote: {w}\n");
    }
    say(&out)
}

/// Whether the model adds up, what the filings prove and whether it could happen, for programs.
fn checks(m: &CompanyModel) -> Vec<Value> {
    let all = m.checks();
    all.iter()
        .map(|c| {
            let f = m.look_at(&m.start, c);
            let area = match c.area {
                Area::Arithmetic => "arithmetic",
                Area::Filings => "filings",
                Area::Plausible => "plausible",
            };
            let result = match f.outcome {
                Outcome::Pass => "pass",
                Outcome::Look => "look",
                Outcome::Untested => "untested",
            };
            json!({ "area": area, "check": c.label, "result": result, "first": f.first, "worst": number(f.worst), "words": f.words })
        })
        .collect()
}

/// What deserves a look, for a reader.
fn questions(m: &CompanyModel) -> String {
    let all = m.questions(&m.start);
    let lines = all.iter().map(|(c, f)| format!("  {}: {}\n", c.label, m.said(c, f)));
    if all.is_empty() { String::new() } else { format!("\nWORTH A LOOK\n{}", lines.collect::<String>()) }
}

/// The peers the app would start with.
fn proposed(library: &Library, o: &Opened, m: &CompanyModel) -> Vec<String> {
    let revenue = ["Revenue.LTM".to_string(), format!("Revenue.{}", m.last_actual)].iter().find_map(|k| m.model.find(k)).map_or(f64::NAN, |c| m.model.get(&m.start, c));
    library.suggest(&o.company, revenue)
}

/// Builds the model again with the companies a screen needs, and prints that screen.
fn deal(library: &Library, o: Opened, id: SheetId, others: &[&str], as_json: bool) -> Result<(), String> {
    let first = match &o.subject {
        Subject::Valued(m) => m,
        Subject::Filings(_, why) => return Err(format!("{}: {why}", o.company.name)),
    };
    if first.is_bank() {
        return Err(format!("{} is a bank, for which borrowing is the business itself, so this model does not apply. Try dcf, simulate or hindcast", first.name));
    }
    let mut names: Vec<String> = others.iter().map(|t| t.to_uppercase().replace('.', "-")).collect();
    let mut seen = std::collections::HashSet::new();
    names.retain(|n| seen.insert(n.clone()));
    if names.contains(&first.ticker) {
        return Err(format!("{} cannot be compared with itself", first.ticker));
    }
    if names.is_empty() && matches!(id, SheetId::Peers | SheetId::Merger | SheetId::Range) {
        names = proposed(library, &o, first);
        if names.is_empty() && id != SheetId::Range {
            return Err(format!("No large US company shares {}'s line of business. Name one yourself", first.ticker));
        }
    }
    let (mut found, failed) = library.parties(&names);
    let mut target = None;
    if id == SheetId::Merger {
        let cap = |p: &tieout_models::Party| p.price.zip(p.basic).map_or(0.0, |(a, b)| a * b);
        let own = first.model.find("MarketCap").map_or(f64::NAN, |c| first.model.get(&first.start, c));
        target = match others {
            [] => found.iter().filter(|p| cap(p) > 0.0 && cap(p) < own).max_by(|a, b| cap(a).total_cmp(&cap(b))).cloned(),
            _ => found.pop(),
        };
        if target.is_none() {
            return Err(failed.first().cloned().unwrap_or_else(|| format!("None of {}'s peers is smaller. Name a target: tieout merger {} TICKER", first.ticker, first.ticker)));
        }
        found.clear();
    }
    if id == SheetId::Peers && found.is_empty() {
        return Err(failed.join(". "));
    }
    let options = Options { peers: found, target, defaults: first.defaults, ..Default::default() };
    let m = CompanyModel::build(&o.company, &o.statements, &o.market, &options).map_err(|e| e.to_string())?;
    let sheet = m.sheets.iter().find(|s| s.id == id).ok_or("There is nothing to show")?;
    let get = |c: tieout_engine::CellId| m.model.get(&m.start, c);
    let ranges = if id == SheetId::Range { m.ranges(&m.start) } else { vec![] };
    let choices = if id == SheetId::Options { m.options(&m.start) } else { None };
    if as_json {
        let rows: Vec<Value> = if id == SheetId::Range {
            ranges.iter().map(|r| json!({ "method": r.label, "low": number(r.low), "middle": number(r.mid), "high": number(r.high), "ends": r.note })).collect()
        } else {
            let row = |r: &tieout_models::Row| {
                let v: Vec<Value> = r.cells.iter().map(|c| c.map_or(Value::Null, |c| number(get(c)))).collect();
                let key = r.cells.iter().flatten().next().map(|&c| m.model.cell(c).key.split('.').next().unwrap_or_default().to_string());
                json!({ "key": key, "label": r.label, "values": v })
            };
            sheet.rows.iter().filter(|r| r.style != Style::Heading).map(row).collect()
        };
        let mut v = json!({
            "company": m.name, "ticker": m.ticker, "data": o.origin, "price_date": m.price_date,
            "target": options.target.as_ref().map(|t| &t.ticker), "peers": options.peers.iter().map(|p| &p.ticker).collect::<Vec<_>>(),
            "columns": sheet.columns, "rows": rows, "checks": checks(&m), "not_read": failed, "notes": m.warnings,
        });
        if id == SheetId::Credit {
            v["rating"] = json!(m.rating(m.model.find("InterestCoverage").map_or(f64::NAN, get)));
        }
        if let Some(c) = &choices {
            v["choices"] = depth::choices_json(c);
        }
        return say(&(serde_json::to_string_pretty(&v).unwrap() + "\n"));
    }
    let mut out = format!("{} ({}). {}\n", m.name, m.ticker, o.origin);
    if let Some(t) = &options.target {
        out += &format!("Buys {} ({})\n", t.name, t.ticker);
    }
    if id == SheetId::Range {
        out += &format!("\n{:40}{:>12}{:>12}{:>12}\n", "Value per share", "Low", "Middle", "High");
        for r in &ranges {
            let s = |x| format::alone(Unit::PerShare, x);
            out += &format!("{:40}{:>12}{:>12}{:>12}\n", r.label, s(r.low), if r.mid.is_nan() && r.history { "·".into() } else { s(r.mid) }, s(r.high));
        }
        out += &format!("{:40}{:>12}{:>12}\n", "Today's price", "", format::alone(Unit::PerShare, get(m.keys.price)));
    } else {
        let mut titled = false;
        for (i, r) in sheet.rows.iter().enumerate() {
            if r.style == Style::Heading {
                if r.names.is_empty() {
                    out += &format!("\n{}\n", r.label.to_uppercase());
                } else {
                    let names: String = r.names.iter().map(|n| format!("{:>11}", n.0)).collect();
                    out += &format!("\n{:42}{names}\n", r.label.to_uppercase());
                }
                continue;
            }
            if i >= sheet.terms && r.cells.len() > 1 && !titled {
                titled = true;
                // Long headings are cut to their last word, the year or measure they differ by.
                out += &format!("{:42}", "");
                let short = ["Market", "EV", "Growth", "Margin", "EV/Rev", "EV/EBITDA", "EV/EBIT", "P/E", "EV/Rev", "EV/EBITDA", "EV/EBIT", "P/E"];
                for (j, c) in sheet.columns.iter().enumerate() {
                    out += &format!("{:>11}", if id == SheetId::Peers { short[j] } else { c });
                }
                out.push('\n');
            }
            out += &format!("  {:40}", r.label.chars().take(39).collect::<String>());
            for c in &r.cells {
                let v = c.map_or("·".into(), |c| if r.cells.len() == 1 { format::alone(m.model.cell(c).unit, get(c)) } else { format::grid(m.model.cell(c).unit, get(c)) });
                out += &format!("{v:>11}");
            }
            out.push('\n');
        }
        if id == SheetId::Credit && m.model.find("LeftForOwners").is_some_and(|c| get(c) > 0.0) {
            out += "\nEven on earnings that barely pay its way it would be worth more than it owes, so the last part\nshows who ranks where rather than a likely loss.\n";
        }
        if id == SheetId::Peers {
            out += &format!("\nMultiples: first the last twelve months, then {}.\n", sheet.columns[8].rsplit(", ").next().unwrap_or_default());
        }
        if titled {
            out += "\nIn tables, dollars are in millions.\n";
        }
    }
    if id == SheetId::Credit {
        let rating = m.rating(m.model.find("InterestCoverage").map_or(f64::NAN, get));
        out += &format!("\nRating implied by interest coverage: {}\n", rating.unwrap_or("n/a"));
    }
    if let Some(c) = &choices {
        out += &depth::choices_text(c);
    }
    out += &questions(&m);
    for w in failed.iter().chain(&m.warnings) {
        out += &format!("\nNote: {w}\n");
    }
    say(&out)
}

fn export(library: &Library, o: &Opened, file: Option<PathBuf>, target: Option<&str>) -> Result<(), String> {
    let Some(m) = o.subject.valued() else { return Err(format!("{} has no model to export", o.company.name)) };
    let path = file.unwrap_or_else(|| usual_name(m));
    let again = format!("tieout export {} FILE", m.ticker);
    free(&path, &again)?;
    let target = match target.map(|t| t.to_uppercase().replace('.', "-")) {
        Some(_) if m.is_bank() => return Err(format!("{} is a bank, and has no merger to show", m.name)),
        Some(t) if t == m.ticker => return Err(format!("{t} cannot buy itself")),
        Some(t) => {
            let (mut found, failed) = library.parties(std::slice::from_ref(&t));
            Some(found.pop().ok_or_else(|| failed.first().cloned().unwrap_or(format!("{t} could not be opened")))?)
        }
        None => None,
    };
    let (peers, failed) = library.parties(&proposed(library, o, m));
    for e in failed {
        eprintln!("tieout: left out a peer. {e}");
    }
    let full = CompanyModel::build(&o.company, &o.statements, &o.market, &Options { peers, target, defaults: m.defaults, ..Default::default() }).map_err(|e| e.to_string())?;
    let bytes = full.to_xlsx(&full.start).map_err(|e| e.to_string())?;
    save(&path, &bytes, &again)?;
    say(&format!("Saved {}\n", path.display()))
}

/// What a workbook is called if nobody says.
fn usual_name(m: &CompanyModel) -> PathBuf {
    format!("{}-{}.xlsx", m.ticker.replace(|c: char| !c.is_ascii_alphanumeric(), "-"), m.price_date).into()
}

fn taken(path: &Path, again: &str) -> String {
    format!("{} already exists. Give another name: {again}", path.display())
}

/// Refuses a name that is in use, before any work is done.
fn free(path: &Path, again: &str) -> Result<(), String> {
    if path.exists() { Err(taken(path, again)) } else { Ok(()) }
}

/// Writes a new file, and never over another.
fn save(path: &Path, bytes: &[u8], again: &str) -> Result<(), String> {
    let mut f = std::fs::File::create_new(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::AlreadyExists => taken(path, again),
        _ => format!("{}: {e}", path.display()),
    })?;
    f.write_all(bytes).map_err(|e| e.to_string())
}
