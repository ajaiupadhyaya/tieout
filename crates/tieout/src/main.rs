//! `tieout`: the terminal app, and the same models from the command line.

mod load;

use std::io::{IsTerminal, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use load::Library;
use serde_json::{Value, json};
use tieout_data::{How, Line, TieStatus};
use tieout_engine::Kind;
use tieout_models::{SheetId, Style};
use tieout_tui::{App, Failure, Opened, Settings, Source, Subject, Theme, format};

const HELP: &str = "\
Tieout: company models that trace every figure to its filing.

  tieout [TICKER]                  open the app
  tieout statements TICKER         print the filed statements
  tieout dcf TICKER                print the valuation
  tieout export TICKER [FILE]      write an Excel workbook with live formulas
  tieout contact [NAME EMAIL]      show or set how you introduce yourself to SEC
  tieout contact --forget          delete it

  --json        print machine-readable output (statements, dcf)
  --offline     use only the cache and the six companies that ship with the app
  --no-motion   no animation

A TICKER can also be an SEC company number, such as 21344.
Models show what assumptions imply. They are not investment advice.
";

fn main() -> ExitCode {
    let mut words = vec![];
    let (mut json, mut offline, mut motion, mut forget) = (false, false, std::env::var_os("NO_MOTION").is_none(), false);
    for a in std::env::args().skip(1) {
        match a.as_str() {
            "--json" => json = true,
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
    let library = Library::new(Library::default_home(), offline);
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let result = match words[..] {
        ["statements", t] => open(&library, t).and_then(|o| statements(&o, json)),
        ["dcf", t] => open(&library, t).and_then(|o| dcf(&o, json)),
        ["export", t] => open(&library, t).and_then(|o| export(&o, None)),
        ["export", t, file] => open(&library, t).and_then(|o| export(&o, Some(file.into()))),
        ["statements" | "dcf" | "export"] => Err(format!("Which company? For example: tieout {} KO", words[0])),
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
    library.load(ticker).map_err(|e| match e {
        Failure::Other(e) => e,
        Failure::NeedsContact => format!(
            "To look up {ticker}, SEC asks who is calling. Run: tieout contact \"Your Name you@example.com\"\n\
             It is kept on this computer and sent only to sec.gov. An SEC company number works without it."
        ),
    })
}

fn app(library: Library, ticker: Option<&str>, motion: bool) -> Result<(), String> {
    if !std::io::stdout().is_terminal() || !std::io::stdin().is_terminal() {
        return Err("The app needs a terminal. For output in a pipe, use tieout dcf TICKER --json".into());
    }
    let export_dir = std::env::current_dir().map_err(|e| e.to_string())?;
    let mut app = App::new(Arc::new(library), Settings { motion, theme: Theme::detect(), export_dir });
    if let Some(t) = ticker {
        app.open(&t.to_uppercase());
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
    let mut out = format!("{} ({}), US$ millions. {}\n\n{:36}", b.name, b.ticker, o.origin, "");
    for c in &sheet.columns {
        out += &format!("{c:>11}");
    }
    out.push('\n');
    for r in &sheet.rows {
        if r.style == Style::Heading {
            out += &format!("\n{}\n", r.label.to_uppercase());
            continue;
        }
        out += &format!("{:36}", r.label.chars().take(35).collect::<String>());
        for c in &r.cells {
            let v = c.map_or("·".into(), |c| format::grid(b.model.cell(c).unit, b.model.get(&b.start, c)));
            out += &format!("{v:>11}");
        }
        out.push('\n');
    }
    out += &format!("\n{:36}", "Checks that tie");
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
            "price_implies": { "extra_growth_every_year": implied.growth, "extra_margin_every_year": implied.margin },
            "missing": missing, "notes": m.warnings,
            "assumptions": cells(|k| k == Kind::Input), "calculated": cells(|k| k == Kind::Formula),
        });
        return say(&(serde_json::to_string_pretty(&v).unwrap() + "\n"));
    }
    let mut out = format!("{} ({}). {}\n", m.name, m.ticker, o.origin);
    for sheet in m.sheets.iter().filter(|s| matches!(s.id, SheetId::Capital | SheetId::Value)) {
        for r in &sheet.rows {
            match r.cells.first() {
                None => out += &format!("\n{}\n", r.label.to_uppercase()),
                Some(Some(c)) => out += &format!("  {:36}{:>12}\n", r.label, format::alone(m.model.cell(*c).unit, get(*c))),
                Some(None) => {}
            }
        }
    }
    if !missing.is_empty() {
        out += &format!("\nNo source gave: {}. Open the app to type it in.\n", missing.join(", "));
    }
    for w in &m.warnings {
        out += &format!("\nNote: {w}\n");
    }
    say(&out)
}

fn export(o: &Opened, file: Option<PathBuf>) -> Result<(), String> {
    let Some(m) = o.subject.valued() else { return Err(format!("{} has no model to export", o.company.name)) };
    let path = file.unwrap_or_else(|| format!("{}-{}.xlsx", m.ticker.replace(|c: char| !c.is_ascii_alphanumeric(), "-"), m.price_date).into());
    let bytes = m.to_xlsx(&m.start).map_err(|e| e.to_string())?;
    let mut f = std::fs::File::create_new(&path).map_err(|e| match e.kind() {
        std::io::ErrorKind::AlreadyExists => format!("{} already exists. Give another name: tieout export {} FILE", path.display(), m.ticker),
        _ => format!("{}: {e}", path.display()),
    })?;
    f.write_all(&bytes).map_err(|e| e.to_string())?;
    say(&format!("Saved {}\n", path.display()))
}
