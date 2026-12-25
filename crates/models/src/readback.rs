//! Reads a workbook back after a person has changed it.
//!
//! The Sources tab says where every figure is and what Tieout itself would use there, so what a
//! person changed can be told from the file alone, whatever has been filed or traded since.
//! Changed assumptions are taken into a model, new or old. Nothing else is, and everything that
//! is left behind is listed with the reason.
//!
//! If the model still has the cells it had, [`CompanyModel::audit`] goes further: it writes the
//! workbook again from what the file holds and compares the two, cell by cell.

use std::collections::{HashMap, HashSet};
use std::io::Cursor;

use calamine::{Data, DataType, Range, Reader, Xlsx};
use tieout_engine::{CellId, Kind, State, Unit};

use crate::cases::Case;
use crate::company::{CompanyModel, Defaults};
use crate::export::formula::Spot;
use crate::export::place::CASES;
use crate::export::{self, taken};
use crate::limits::limits;

/// Two figures of a workbook are the same if they differ by less than this part of them: some
/// programs save fewer digits than they work with.
const SAVED: f64 = 1e-12;
/// How closely the workbook has to agree with the engine.
const AGREES: f64 = 1e-9;
/// How a missing figure is written.
const MISSING: &str = "NA()";
/// Largest file that is read, in bytes. An export has less than a million.
const LARGEST: usize = 100_000_000;

/// What a cell holds.
#[derive(Clone, Debug, PartialEq)]
enum Held {
    Number(f64),
    Words(String),
    Error(String),
    Nothing,
    /// A formula that no program has worked out yet.
    Unsolved,
}

impl Held {
    fn number(&self) -> Option<f64> {
        if let Held::Number(x) = self { Some(*x) } else { None }
    }
    /// What it counts as in a formula: a blank is zero in Excel, and words are an error.
    fn counts_as(&self) -> f64 {
        match self {
            Held::Number(x) => *x,
            Held::Nothing => 0.0,
            _ => f64::NAN,
        }
    }
    fn words(&self) -> String {
        match self {
            Held::Number(x) => format!("{x}"),
            Held::Words(t) => format!("“{t}”"),
            Held::Error(e) => e.clone(),
            Held::Nothing => "nothing".into(),
            Held::Unsolved => "a formula without its result".into(),
        }
    }
}

struct Tab {
    name: String,
    values: Range<Data>,
    formulas: Range<String>,
}

impl Tab {
    fn formula(&self, (row, col): (u32, u32)) -> Option<&str> {
        self.formulas.get_value((row, col)).map(String::as_str).filter(|f| !f.is_empty())
    }
    fn held(&self, at: (u32, u32)) -> Held {
        match self.values.get_value(at) {
            None | Some(Data::Empty) if self.formula(at).is_some_and(|f| plain(f) == MISSING) => Held::Error("#N/A".into()),
            None | Some(Data::Empty) if self.formula(at).is_some() => Held::Unsolved,
            None | Some(Data::Empty) => Held::Nothing,
            Some(Data::String(t)) if t.trim().is_empty() => Held::Nothing,
            Some(Data::String(t)) => Held::Words(t.trim().chars().take(60).collect()),
            Some(Data::Bool(b)) => Held::Words(b.to_string().to_uppercase()),
            Some(Data::Error(e)) => Held::Error(e.to_string()),
            Some(Data::DateTime(d)) => Held::Number(d.as_f64()),
            Some(x) => x.as_f64().filter(|x| x.is_finite()).map_or_else(|| Held::Words(x.to_string()), Held::Number),
        }
    }
    fn words(&self, at: (u32, u32)) -> String {
        match self.held(at) {
            Held::Words(t) => t,
            _ => String::new(),
        }
    }
    fn end(&self) -> (u32, u32) {
        let (a, b) = (self.values.end().unwrap_or_default(), self.formulas.end().unwrap_or_default());
        (a.0.max(b.0), a.1.max(b.1))
    }
}

/// A place in the file: the name of its tab, and row and column from zero.
type At = (String, (u32, u32));

fn shown_at(at: &At) -> String {
    format!("{}!{}", at.0, Spot { sheet: 0, row: at.1.0, col: at.1.1 as u16 }.cell())
}

/// `$B$7` as row and column from zero.
fn cell_of(text: &str) -> Option<(u32, u32)> {
    let text = text.replace('$', "");
    let n = text.find(|c: char| c.is_ascii_digit())?;
    let (letters, digits) = text.split_at(n);
    if letters.is_empty() || letters.len() > 3 || !letters.chars().all(|c| c.is_ascii_uppercase()) {
        return None;
    }
    let col = letters.bytes().fold(0, |n, c| n * 26 + u32::from(c - b'A' + 1));
    Some((digits.parse::<u32>().ok()?.checked_sub(1)?, col - 1))
}

/// A formula that is only another cell, such as `Value!$B$7`.
fn link(text: &str, here: &str) -> Option<At> {
    let (tab, cell) = text.trim_start_matches(['=', '+']).rsplit_once('!').unwrap_or((here, text.trim_start_matches(['=', '+'])));
    Some((tab.trim_matches('\'').replace("''", "'"), cell_of(cell)?))
}

/// The cells of the list in `INDEX(C21:F21,$B$6)`.
fn list(text: &str) -> Option<Vec<(u32, u32)>> {
    let (a, b) = text.trim_start_matches('=').strip_prefix("INDEX(")?.split_once(',')?.0.split_once(':')?;
    let ((top, left), (bottom, right)) = (cell_of(a)?, cell_of(b)?);
    // One row or one column of cases, and no more of them than anyone would make.
    ((top == bottom || left == right) && bottom >= top && right >= left && bottom - top + right - left < 1000)
        .then(|| (top..=bottom).flat_map(|r| (left..=right).map(move |c| (r, c))).collect())
}

/// A formula without what programs write in their own way.
fn plain(text: &str) -> String {
    let (mut out, mut quoted) = (String::new(), false);
    for c in text.trim_start_matches('=').chars() {
        quoted ^= c == '"';
        match c {
            _ if quoted => out.push(c),
            ' ' | '\'' => {}
            c => out.push(c.to_ascii_uppercase()),
        }
    }
    let out = out.replace("_XLFN.", "");
    // What a check says of an error depends on whether it had anything to look at when it was written.
    if out.contains("\"LOOK\"") { out.replace("\"n/a\"", "\"LOOK\"") } else { out }
}

/// For each tab, by its name in capitals: where each row of the workbook as written is now.
type Rows = HashMap<String, Vec<u32>>;

/// Finds the rows of a tab again after others were inserted among them, by their labels. `homes`
/// are places known both ways, and all of them have to fit.
fn aligned(want: &Tab, have: &Tab, homes: &[((u32, u32), (u32, u32))]) -> Option<Vec<u32>> {
    let (mut out, mut found, mut lost) = (vec![], 0, 0);
    let known: HashMap<u32, u32> = homes.iter().map(|(a, b)| (a.0, b.0)).collect();
    let mut next = 0;
    for row in 0..=want.end().0 {
        let label = want.words((row, 0));
        let worked_out = want.formula((row, 0)).is_some();
        let here = known.get(&row).copied().or_else(|| {
            if label.is_empty() || worked_out {
                return None;
            }
            let at = (next..=have.end().0).find(|&r| have.words((r, 0)) == label);
            lost += u32::from(at.is_none());
            at
        });
        found += u32::from(here.is_some());
        out.push(here.unwrap_or(next));
        next = out[out.len() - 1] + 1;
    }
    let fits = homes.iter().all(|(a, b)| a.1 == b.1) && out.windows(2).all(|w| w[0] < w[1]);
    (fits && lost * 10 <= found).then_some(out)
}

/// A formula, in the form of [`plain`], as it reads once rows have moved. None if it reads a tab whose rows are not known.
fn moved(text: &str, here: &str, rows: &Rows) -> Option<String> {
    let (mut out, mut word, mut tab, mut quoted) = (String::new(), String::new(), here.to_uppercase(), false);
    let own = tab.clone();
    let mut last = own.clone();
    for c in text.chars().chain(['\0']) {
        if !quoted && (c.is_ascii_alphanumeric() || matches!(c, '$' | '_' | '.')) {
            word.push(c);
            continue;
        }
        if !quoted && c == '!' {
            tab = word.clone();
        } else if let Some((row, _)) = cell_of(&word).filter(|_| c != '(') {
            // The end of a range is on the tab of its start.
            let on = if out.ends_with(':') { &last } else { &tab };
            let to = *rows.get(on)?.get(row as usize)? + 1;
            let n = word.rfind(|c: char| !c.is_ascii_digit()).map_or(0, |n| n + 1);
            word = format!("{}{to}", &word[..n]);
            last = on.clone();
            tab = own.clone();
        }
        out += &std::mem::take(&mut word);
        quoted ^= c == '"';
        if c != '\0' {
            out.push(c);
        }
    }
    Some(out)
}

/// One figure of the workbook, as its Sources tab describes it.
struct Figure {
    key: String,
    /// Where it stands on the tab that shows it.
    home: At,
    label: String,
    kind: String,
    /// Where it is, or for one that differs by case the cell of each case.
    at: Vec<At>,
    /// What each of those cells holds. One is enough if all cases share it.
    now: Vec<Held>,
    /// What Tieout itself had there, for each case that it made. Not a number if it had nothing.
    was: Vec<Option<f64>>,
    by_case: bool,
    /// Where a figure that differs by case is read, if someone typed over that.
    over: Option<At>,
}

impl Figure {
    /// What case `i` holds.
    fn of(&self, i: usize) -> &Held {
        self.now.get(i).unwrap_or(&self.now[0])
    }
    /// What Tieout had in case `i`. A case it did not make is measured against the first.
    fn ours(&self, i: usize) -> f64 {
        self.was.get(i).copied().flatten().or(self.was.first().copied().flatten()).unwrap_or(f64::NAN)
    }
    fn is_as_it_was(&self, i: usize) -> bool {
        let was = self.ours(i);
        match self.of(i) {
            Held::Number(x) => same(*x, was, SAVED, 0.0),
            // Nothing is not the same: a blank counts as zero.
            Held::Error(_) => was.is_nan(),
            _ => false,
        }
    }
}

fn same(a: f64, b: f64, part: f64, room: f64) -> bool {
    a == b || a.is_nan() && b.is_nan() || (a - b).abs() <= part * a.abs().max(b.abs()) + room
}

/// Why a file could not be read back.
#[derive(Debug, PartialEq)]
pub struct ReadError(pub String);
impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for ReadError {}

/// A workbook that Tieout wrote, as it came back.
pub struct Returned {
    pub ticker: String,
    pub cik: u64,
    /// The companies it was compared with, and the one it buys.
    pub peers: Vec<String>,
    pub buys: Option<String>,
    /// Where its default growth and margins came from.
    pub defaults: Defaults,
    /// The name of each case, and whether Tieout made it.
    cases: Vec<(Held, At, bool)>,
    in_use: Held,
    figures: Vec<Figure>,
    tabs: Vec<Tab>,
}

/// An assumption that a person changed, as it is taken into the model. In the units of the model.
#[derive(Clone, Debug)]
pub struct Change {
    pub key: String,
    /// Its name, with its year or company.
    pub label: String,
    pub unit: Unit,
    /// The case it belongs to, or none if every case has it.
    pub case: Option<String>,
    /// What Tieout had when it wrote the workbook, and what it would use now.
    pub was: f64,
    pub ours: f64,
    pub now: f64,
    /// It was typed as a formula, and only what that came to is kept.
    pub formula: bool,
}

/// Something a person changed that is not taken into the model.
#[derive(Clone, Debug)]
pub struct Refusal {
    pub label: String,
    pub at: String,
    /// What is there.
    pub holds: String,
    pub why: String,
}

/// The cases of a workbook in a model.
pub struct Taken {
    pub cases: Vec<Case>,
    pub live: usize,
    pub kept: Vec<Change>,
    pub refused: Vec<Refusal>,
}

/// A cell whose formula is not the one Tieout wrote.
#[derive(Clone, Debug)]
pub struct Rewritten {
    pub label: String,
    pub at: String,
    pub was: String,
    /// The formula there now, or the figure typed over it.
    pub now: String,
    /// It stands alone in a row of formulas that can be copied across.
    pub breaks_row: bool,
}

/// A figure the workbook and the engine do not agree on, in the units of the workbook. Not a
/// number stands for an error value.
#[derive(Clone, Debug)]
pub struct Apart {
    pub label: String,
    pub at: String,
    pub unit: Option<Unit>,
    pub workbook: f64,
    pub engine: f64,
}

/// A check that asks for a look in the workbook.
#[derive(Clone, Debug)]
pub struct Asks {
    pub label: String,
    pub at: String,
    /// The engine asks too, so it is a question about the plan and not about the file.
    pub engine: bool,
}

/// What a comparison with the engine found.
#[derive(Default)]
pub struct Audit {
    /// Why the formulas, or the figures, could not be compared.
    pub limits: Vec<String>,
    pub rewritten: Vec<Rewritten>,
    /// Typed figures outside the model that were changed: they are not kept.
    pub settings: Vec<Refusal>,
    /// Where the workbook first departs from the engine, and how many figures follow from there.
    pub apart: Vec<Apart>,
    pub follow: usize,
    pub asks: Vec<Asks>,
    /// How many cells were added to each tab.
    pub added: Vec<(String, usize)>,
}

impl Audit {
    /// Nothing is wrong with the file. A question about the plan is not a fault.
    pub fn is_sound(&self) -> bool {
        self.rewritten.is_empty() && self.settings.is_empty() && self.apart.is_empty() && self.asks.iter().all(|a| a.engine)
    }
}

fn tabs(bytes: &[u8]) -> Result<Vec<Tab>, ReadError> {
    let bad = |e: calamine::XlsxError| ReadError(format!("it cannot be read as an Excel workbook: {e}"));
    let mut book: Xlsx<_> = Xlsx::new(Cursor::new(bytes)).map_err(bad)?;
    let names = book.sheet_names().to_vec();
    names.into_iter().map(|name| Ok(Tab { values: book.worksheet_range(&name).map_err(bad)?, formulas: book.worksheet_formula(&name).map_err(bad)?, name })).collect()
}

/// Columns of the Sources tab, found by their headings.
struct Columns {
    head: u32,
    key: u32,
    line: u32,
    period: u32,
    kind: u32,
    place: u32,
    basis: u32,
    now: u32,
    shown: u32,
    /// The first of those that say what Tieout itself would use.
    ours: u32,
}

impl Returned {
    /// Reads what a person changed in a workbook that Tieout wrote.
    pub fn read(bytes: &[u8]) -> Result<Returned, ReadError> {
        if bytes.len() > LARGEST {
            return Err(ReadError("it is too large to be a workbook from Tieout".into()));
        }
        let tabs = tabs(bytes)?;
        let not_ours = || ReadError("it is not a workbook from Tieout: it has no Sources tab that lists its figures".into());
        let found = tabs.iter().find_map(|t| Some((t, (0..t.end().0.min(50)).find(|&r| (0..4).any(|c| t.words((r, c)) == "Key"))?)));
        let (sources, head) = found.ok_or_else(not_ours)?;
        let wide = sources.end().1;
        let column = |name: &str| (0..=wide).find(|&c| sources.words((head, c)) == name);
        let old = || ReadError("it was written before Tieout could read a workbook back. Export it again and make the changes there".into());
        let all = || Some(Columns { head, key: column("Key")?, line: column("Line")?, period: column("Period")?, kind: column("Kind")?, place: column("Where")?, basis: column("Basis")?, now: column("Now")?, shown: column("Shown")?, ours: column("Shown")? + 1 });
        let cols = all().ok_or_else(old)?;
        let about = |name: &str| (0..head).find_map(|r| (0..=wide).find(|&c| sources.words((r, c)) == name).map(|c| (r, c + 1)));
        let answer = |name: &str| about(name).map(|at| sources.words(at)).filter(|t| !t.is_empty() && t != export::NONE);
        let number = about(export::NUMBER).ok_or_else(old)?;
        let cik = answer(export::NUMBER).and_then(|n| n.parse().ok()).or_else(|| sources.held(number).number().map(|x| x as u64)).ok_or_else(old)?;
        let ticker = answer(export::COMPANY).ok_or_else(old)?;

        let mut out = Returned {
            ticker,
            cik,
            peers: answer(export::PEERS).map_or(vec![], |t| t.split_whitespace().map(String::from).collect()),
            buys: answer(export::BUYS),
            defaults: if answer(export::DEFAULTS).is_some_and(|t| t == export::LEARNED) { Defaults::Learned } else { Defaults::Averages },
            cases: vec![],
            in_use: about(export::ON_SHOW).map_or(Held::Nothing, |at| sources.held(at)),
            figures: vec![],
            tabs: vec![],
        };
        // A heading over the figures of each case, which reads its name from the Cases tab.
        for col in cols.ours..=wide {
            let at = (cols.head, col);
            let name = sources.held(at);
            if name == Held::Nothing {
                break;
            }
            let home = sources.formula(at).and_then(|f| link(f, &sources.name)).unwrap_or((sources.name.clone(), at));
            out.cases.push((name, home, false));
        }
        if out.cases.is_empty() {
            return Err(old());
        }
        let tab = |name: &str| tabs.iter().find(|t| t.name == name);
        if let Some(at) = about(export::ON_SHOW).and_then(|at| link(sources.formula(at)?, &sources.name)) {
            out.in_use = tab(&at.0).map_or(Held::Nothing, |t| t.held(at.1));
        }
        for (name, at, _) in &mut out.cases {
            *name = tab(&at.0).map_or(Held::Nothing, |t| t.held(at.1));
        }
        let mut seen = HashSet::new();
        for row in head + 1..=sources.end().0 {
            let key = sources.words((row, cols.key));
            if key.is_empty() || !seen.insert(key.clone()) {
                continue;
            }
            let period = sources.words((row, cols.period));
            let label = sources.words((row, cols.line));
            let figure = Figure {
                label: if period.is_empty() { label } else { format!("{label}, {period}") },
                kind: sources.words((row, cols.kind)),
                at: vec![],
                now: vec![],
                was: (0..out.cases.len() as u32)
                    .map(|i| match sources.held((row, cols.ours + i)) {
                        Held::Number(x) => Some(x),
                        Held::Words(t) if t == export::NONE => Some(f64::NAN),
                        _ => None,
                    })
                    .collect(),
                by_case: sources.words((row, cols.basis)).starts_with(export::BY_CASE.split(':').next().expect("it has a first word")),
                over: None,
                home: (String::new(), (0, 0)),
                key,
            };
            // The link to a figure moves with it when rows are inserted. The words do not.
            let home = sources.formula((row, cols.now)).or(sources.formula((row, cols.shown))).and_then(|f| link(f, &sources.name)).or_else(|| link(&sources.words((row, cols.place)), &sources.name));
            let home = home.ok_or_else(|| ReadError(format!("its Sources tab does not say where {} is", figure.label)))?;
            out.figures.push(Self::find(figure, home, out.cases.len(), &tab));
        }
        for (i, c) in out.cases.iter_mut().enumerate() {
            c.2 = i == 0 || out.figures.iter().any(|f| f.by_case && f.was[i].is_some());
        }
        if out.figures.is_empty() {
            return Err(not_ours());
        }
        out.tabs = tabs;
        Ok(out)
    }

    /// Follows a figure to the cells a person would type in.
    fn find<'t>(mut f: Figure, home: At, cases: usize, tab: &impl Fn(&str) -> Option<&'t Tab>) -> Figure {
        f.home = home.clone();
        let formula = |at: &At| tab(&at.0).and_then(|t| t.formula(at.1));
        let held = |at: &At| tab(&at.0).map_or(Held::Nothing, |t| t.held(at.1));
        if f.by_case {
            // It is read from the line of the case in use, which picks one from a list.
            let line = formula(&home).and_then(|t| if home.0 == CASES { None } else { link(t, &home.0) });
            let picked = |at: &At| formula(at).and_then(list).filter(|l| l.len() == cases).map(|l| l.into_iter().map(|c| (at.0.clone(), c)).collect::<Vec<At>>());
            match line.as_ref().map(|at| (at, picked(at))) {
                Some((_, Some(cells))) => {
                    f.now = cells.iter().map(held).collect();
                    f.at = cells;
                    return f;
                }
                // Typed over on the way, so every case has what is there.
                Some((at, None)) => f.over = Some(at.clone()),
                None => f.over = Some(home.clone()),
            }
        }
        let at = f.over.clone().unwrap_or(home);
        f.now = vec![held(&at)];
        f.at = vec![at];
        f
    }

    fn tab(&self, name: &str) -> Option<&Tab> {
        self.tabs.iter().find(|t| t.name == name)
    }
    fn formula(&self, at: &At) -> Option<&str> {
        self.tab(&at.0)?.formula(at.1)
    }
    fn case_name(&self, i: usize) -> String {
        if let Held::Words(t) = &self.cases[i].0 { t.clone() } else { format!("Case {}", i + 1) }
    }
}

impl CompanyModel {
    /// Takes the changes of a workbook into this model. All else is as the model has it now: a
    /// figure nobody touched follows its source, so a new price or filing comes through.
    ///
    /// A change is taken only if it is a number within the limits of its assumption.
    pub fn take(&self, r: &Returned) -> Taken {
        let model = &self.model;
        let opened = self.cases(&self.start);
        let mut refused = vec![];
        let mut cases: Vec<Case> = (0..r.cases.len())
            .map(|i| match opened.get(i).filter(|_| r.cases[i].2) {
                Some(c) => Case { name: r.case_name(i), ..c.clone() },
                None => Case { name: r.case_name(i), about: "Added by hand, and read back from a workbook".into(), state: self.start.clone(), own: HashMap::new() },
            })
            .collect();
        for (name, at, _) in &r.cases {
            if !matches!(name, Held::Words(_)) {
                refused.push(Refusal { label: "The name of a case".into(), at: shown_at(at), holds: name.words(), why: "a name is words".into() });
            }
        }
        let ours: Vec<State> = cases.iter().map(|c| c.state.clone()).collect();
        let mut kept: Vec<Change> = vec![];
        let mut edits: Vec<Vec<(CellId, f64)>> = vec![vec![]; cases.len()];
        for f in &r.figures {
            let refuse = |i: usize, why: String| Refusal { label: f.label.clone(), at: shown_at(&f.at[i]), holds: f.now[i].words(), why };
            if f.kind == "formula" {
                if r.formula(&f.at[0]).is_none() {
                    refused.push(refuse(0, "it is worked out by a formula, which was typed over. Tieout puts the formula back".into()));
                }
                continue;
            }
            let changed: Vec<usize> = (0..f.now.len()).filter(|&i| !f.is_as_it_was(i) || f.over.is_some() && (0..cases.len()).any(|i| !f.is_as_it_was(i))).collect();
            if changed.is_empty() {
                continue;
            }
            let id = model.find(&f.key);
            let kind = id.map(|c| model.cell(c).kind);
            // One figure for every case is one change, whether it was typed once or beside each case.
            let shared = f.now.len() == 1 || changed.len() == cases.len() && f.now.iter().all(|x| *x == f.now[0]);
            for &i in if shared { &changed[..1] } else { &changed[..] } {
                let name = if shared { String::new() } else { format!(" in {}", r.case_name(i)) };
                let mut no = |why: &str| {
                    let mut x = refuse(i, why.into());
                    x.label += &name;
                    refused.push(x);
                };
                match f.kind.as_str() {
                    "filed" => { no("it is a filed figure, and those stay as they were filed"); continue }
                    "given" => { no("it comes from its source, not from an assumption"); continue }
                    _ => {}
                }
                // A plain figure over the link holds for every case. A formula could give each its own.
                if f.over.is_some() && r.formula(&f.at[i]).is_some_and(|t| t.chars().any(|c| c.is_ascii_alphabetic())) {
                    no("it differs by case, and its link to the Cases tab was replaced by a formula. Change it on the Cases tab");
                    continue;
                }
                let (Some(c), Some(Kind::Input)) = (id, kind) else {
                    no("the model has no such assumption any more. Its year may have been reported since, or a company left out");
                    continue;
                };
                let cell = model.cell(c);
                let x = match f.of(i) {
                    Held::Number(x) => taken(cell.unit, *x),
                    Held::Nothing => { no("a blank is not a number, and Excel counts it as zero"); continue }
                    Held::Unsolved => { no("the formula there has no saved result. Open the file in Excel, save it and try again"); continue }
                    _ => { no("it is not a number"); continue }
                };
                let (lo, hi) = limits(cell);
                if !(lo..=hi).contains(&x) {
                    no(&format!("it has to be {}", match (lo <= -1e15, hi >= 1e15) {
                        (true, _) => "a smaller number".to_string(),
                        (_, true) => format!("no less than {}", export::said(cell.unit, lo)),
                        _ => format!("from {} to {}", export::said(cell.unit, lo), export::said(cell.unit, hi)),
                    }));
                    continue;
                }
                if cell.unit == Unit::Switch && x != 0.0 && x != 1.0 {
                    no("it has to be 1 or 0");
                    continue;
                }
                for (j, e) in edits.iter_mut().enumerate() {
                    if shared || i == j {
                        e.push((c, x));
                    }
                }
                kept.push(Change {
                    key: f.key.clone(),
                    label: f.label.clone(),
                    unit: cell.unit,
                    case: (!shared).then(|| r.case_name(i)),
                    was: taken(cell.unit, f.ours(i)),
                    ours: model.get(&ours[i], c),
                    now: x,
                    formula: r.formula(&f.at[i]).is_some(),
                });
            }
        }
        for (case, e) in cases.iter_mut().zip(&edits) {
            model.set(&mut case.state, e);
        }
        // What a case has for itself is what sets it apart from the base case, as in the app.
        let (base, others) = cases.split_first_mut().expect("there is always a base case");
        for case in others {
            for c in model.ids().filter(|&c| model.cell(c).kind == Kind::Input) {
                let x = model.get(&case.state, c);
                if x.to_bits() != model.get(&base.state, c).to_bits() || case.own.contains_key(&c) {
                    case.own.insert(c, x);
                }
            }
        }
        base.own.clear();
        let live = match r.in_use {
            Held::Number(x) if x.fract() == 0.0 && (1.0..=cases.len() as f64).contains(&x) => x as usize - 1,
            _ => {
                refused.push(Refusal { label: "The case on show".into(), at: CASES.into(), holds: r.in_use.words(), why: format!("it is a number from 1 to {}. The first case is used", cases.len()) });
                0
            }
        };
        Taken { cases, live, kept, refused }
    }

    /// The cases with every typed figure as the file has it, whether or not it makes sense.
    fn as_it_is(&self, r: &Returned, t: &Taken) -> Vec<Case> {
        let typed: Vec<(CellId, &Figure)> = r.figures.iter().filter(|f| f.kind != "formula").filter_map(|f| Some((self.model.find(&f.key)?, f))).collect();
        let mut cases = t.cases.clone();
        for (i, case) in cases.iter_mut().enumerate() {
            let all: Vec<_> = typed.iter().map(|&(c, f)| (c, taken(self.model.cell(c).unit, f.of(i).counts_as()))).collect();
            self.model.set(&mut case.state, &all);
        }
        cases
    }

    /// Compares a workbook with the one Tieout would write from the same figures.
    pub fn audit(&self, r: &Returned, t: &Taken) -> Audit {
        let mut out = Audit::default();
        let kind = |c: CellId| match self.model.cell(c).kind {
            Kind::Input => "assumption",
            Kind::Formula => "formula",
            Kind::Filed => "",
        };
        let theirs: HashMap<&str, &str> = r.figures.iter().map(|f| (f.key.as_str(), if matches!(f.kind.as_str(), "filed" | "given") { "" } else { f.kind.as_str() })).collect();
        let ours: HashMap<&str, &str> = self.model.ids().map(|c| (self.model.cell(c).key.as_str(), kind(c))).collect();
        if theirs != ours {
            let gone = r.figures.iter().filter(|f| ours.get(f.key.as_str()) != theirs.get(f.key.as_str())).map(|f| f.label.as_str());
            let come = self.model.ids().filter(|&c| !theirs.contains_key(self.model.cell(c).key.as_str())).map(|c| self.model.cell(c).label.as_str());
            let first = gone.chain(come).next().unwrap_or_default();
            out.limits.push(format!("The model has other lines than when this workbook was written, such as “{first}”: a filing or a company it uses has changed since. So its assumptions were read, but its other formulas, the steps of its tables and anything added to it were not compared"));
            out.asks = r.asks(None);
            return out;
        }
        let cases = self.as_it_is(r, t);
        let by_case: HashSet<CellId> = r.figures.iter().filter(|f| f.by_case).filter_map(|f| self.model.find(&f.key)).collect();
        let written = self.written(&cases, t.live, Some(&by_case)).map_err(|e| e.to_string());
        let (written, want) = match written.and_then(|w| tabs(&w.bytes).map(|t| (w, t)).map_err(|e| e.to_string())) {
            Ok(x) => x,
            Err(e) => {
                out.limits.push(format!("The workbook could not be written again to compare it with: {e}"));
                return out;
            }
        };

        // Where each row of each tab is now.
        let key_at: HashMap<(&str, u32, u32), CellId> = written.home.iter().map(|(&c, s)| ((written.names[s.sheet], s.row, u32::from(s.col)), c)).collect();
        let mut homes: HashMap<&str, Vec<((u32, u32), (u32, u32))>> = HashMap::new();
        for f in &r.figures {
            let Some(s) = self.model.find(&f.key).map(|c| written.home[&c]) else { continue };
            // On a tab of that name, or it is no use.
            if f.home.0 == written.names[s.sheet] {
                homes.entry(written.names[s.sheet]).or_default().push(((s.row, u32::from(s.col)), f.home.1));
            }
        }
        let mut still: HashMap<&str, (&Tab, &Tab)> = HashMap::new();
        let mut rows: Rows = HashMap::new();
        for w in &want {
            let Some(have) = r.tab(&w.name) else {
                out.limits.push(format!("There is no {} tab any more, so it was not compared", w.name));
                continue;
            };
            match aligned(w, have, homes.get(w.name.as_str()).map_or(&[], |h| h)) {
                Some(map) => {
                    still.insert(&w.name, (w, have));
                    rows.insert(w.name.to_uppercase(), map);
                }
                None => out.limits.push(format!("The {} tab was rearranged, so it was not compared", w.name)),
            }
        }
        let solved = |t: &Tab| t.formulas.used_cells().fold((0, 0), |(n, none), (row, col, _)| {
            let start = t.formulas.start().unwrap_or_default();
            (n + 1, none + usize::from(t.held((start.0 + row as u32, start.1 + col as u32)) == Held::Unsolved))
        });
        let (all, unsolved) = still.values().map(|x| solved(x.1)).fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
        let calculated = unsolved * 10 < all;
        if !calculated {
            out.limits.push("The file holds no results, so its figures were not compared. Open it in Excel, save it and check it again".into());
        }

        // Cells a person types in. A formula there is a way to write a number.
        let typed: HashSet<(&str, u32, u32)> = r.figures.iter().filter(|f| f.kind != "formula").flat_map(|f| &f.at).map(|(t, c)| (t.as_str(), c.0, c.1)).collect();
        let mut off: Vec<(Option<CellId>, Apart)> = vec![];
        let mut touched: HashSet<CellId> = HashSet::new();
        for w in &want {
            let Some(&(_, have)) = still.get(w.name.as_str()) else { continue };
            let map = &rows[&w.name.to_uppercase()];
            let mut filled = 0;
            for row in 0..=w.end().0 {
                let label = || w.words((row, 0));
                let mut changed: Vec<Rewritten> = vec![];
                let mut whole = 0;
                for col in 0..=w.end().1 {
                    let at = (map[row as usize], col);
                    filled += usize::from(w.held((row, col)) != Held::Nothing && have.held(at) != Held::Nothing);
                    let Some(formula) = w.formula((row, col)) else { continue };
                    // A missing figure is written as an error, and typing it is what one should do.
                    if plain(formula) == MISSING || typed.contains(&(w.name.as_str(), at.0, at.1)) {
                        continue;
                    }
                    let id = key_at.get(&(w.name.as_str(), row, col)).copied();
                    let name = || id.map_or_else(label, |c| self.named(c));
                    let place = || shown_at(&(w.name.clone(), at));
                    // One that reads a tab that was rearranged cannot be told from one that was changed.
                    let Some(as_moved) = moved(&plain(formula), &w.name, &rows) else { continue };
                    whole += 1;
                    let now = have.formula(at);
                    if now.is_none_or(|f| plain(f) != as_moved) {
                        touched.extend(id);
                        let now = now.map_or_else(|| have.held(at).words(), |f| format!("={f}"));
                        changed.push(Rewritten { label: name(), at: place(), was: format!("={}", if as_moved == plain(formula) { formula } else { &as_moved }), now, breaks_row: false });
                        continue;
                    }
                    if !calculated {
                        continue;
                    }
                    let (a, b) = (have.held(at), w.held((row, col)));
                    let unit = id.map(|c| self.model.cell(c).unit);
                    let room = if unit.is_none_or(|u| matches!(u, Unit::Money | Unit::Shares)) { 1e-6 } else { AGREES };
                    let differ = match (&a, &b) {
                        (Held::Error(_), Held::Error(_)) => false,
                        (Held::Error(_), _) | (_, Held::Error(_)) => true,
                        (Held::Number(a), Held::Number(b)) => !same(*a, *b, AGREES, room),
                        _ => false,
                    };
                    if differ {
                        off.push((id, Apart { label: name(), at: place(), unit, workbook: a.number().unwrap_or(f64::NAN), engine: b.number().unwrap_or(f64::NAN) }));
                    }
                }
                if whole > changed.len() && whole > 2 {
                    changed.iter_mut().for_each(|c| c.breaks_row = true);
                }
                out.rewritten.extend(changed);
            }
            let end = have.end();
            let there = (0..=end.0).map(|row| (0..=end.1).filter(|&col| have.held((row, col)) != Held::Nothing).count()).sum::<usize>();
            if calculated && there > filled {
                out.added.push((w.name.clone(), there - filled));
            }
        }
        for s in &written.settings {
            let name = written.names[s.at.sheet];
            let Some((w, have)) = still.get(name) else { continue };
            let from = (s.at.row, u32::from(s.at.col));
            let at = (rows[&name.to_uppercase()][s.at.row as usize], from.1);
            let (a, b) = (have.held(at), w.held(from));
            if a.number().zip(b.number()).is_none_or(|(a, b)| !same(a, b, SAVED, 0.0)) {
                let why = format!("it is {}, not an assumption. Tieout puts {} back", s.about, b.words());
                out.settings.push(Refusal { label: w.words((from.0, 0)), at: shown_at(&(name.into(), at)), holds: a.words(), why });
            }
        }
        out.asks = r.asks(Some(&want));

        // Only where it starts. All that is worked out from there is off as well.
        let bad: HashSet<CellId> = off.iter().filter_map(|x| x.0).chain(touched.iter().copied()).collect();
        let starts = |x: &(Option<CellId>, Apart)| x.0.is_some_and(|c| !self.model.precedents(c).iter().any(|p| bad.contains(p)));
        let total = off.len();
        let any = off.iter().any(starts);
        // A loop has no start. Without one, and with nothing typed over to blame, the first stand for all.
        out.apart = if any { off.into_iter().filter(starts).map(|x| x.1).collect() } else if touched.is_empty() && out.rewritten.is_empty() { off.into_iter().map(|x| x.1).take(3).collect() } else { vec![] };
        out.follow = total - out.apart.len();
        out
    }

    /// A figure's name with its year or company.
    fn named(&self, c: CellId) -> String {
        let c = self.model.cell(c);
        c.period.as_ref().map_or(c.label.clone(), |p| format!("{}, {p}", c.label))
    }
}

impl Returned {
    /// Every check that asks for a look, and whether it does in the workbook as it should be.
    fn asks(&self, want: Option<&[Tab]>) -> Vec<Asks> {
        let mut out: Vec<Asks> = vec![];
        for t in &self.tabs {
            for (row, col, x) in t.values.used_cells() {
                if !matches!(x, Data::String(s) if s == "LOOK") {
                    continue;
                }
                let start = t.values.start().unwrap_or_default();
                let at = (start.0 + row as u32, start.1 + col as u32);
                let label = t.words((at.0, 0));
                if out.iter().any(|a| a.label == label) {
                    continue;
                }
                let too = |w: &Tab| w.name == t.name && (0..=w.end().0).any(|r| w.words((r, 0)) == label && w.words((r, at.1)) == "LOOK");
                // With nothing to compare it with, it is only passed on.
                out.push(Asks { engine: want.is_none_or(|w| w.iter().any(too)), at: shown_at(&(t.name.clone(), at)), label });
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_and_formulas_are_read_however_a_program_writes_them() {
        assert_eq!(link("Value!$B$7", "X"), Some(("Value".into(), (6, 1))));
        assert_eq!(link("='My tab'!AA10", "X"), Some(("My tab".into(), (9, 26))));
        assert_eq!(link("C4", "Here"), Some(("Here".into(), (3, 2))));
        assert_eq!(link("Value!B7+1", "X"), None);
        assert_eq!(link("0.05", "X"), None);
        assert_eq!(list("INDEX(C21:E21,$B$6)"), Some(vec![(20, 2), (20, 3), (20, 4)]));
        assert_eq!(list("INDEX($C21:$C23,$B$6)").map(|l| l.len()), Some(3));
        assert_eq!(list("INDEX(C21:E22,$B$6)"), None);
        assert_eq!(plain("=_xlfn.AGGREGATE(16, 6, 'Peers'!b2)&\" a b\""), "AGGREGATE(16,6,PEERS!B2)&\" a b\"");
        let rows: Rows = [("A".to_string(), vec![0, 1, 4, 5]), ("B".to_string(), vec![3, 4])].into();
        assert_eq!(moved("SUM($C2:$C4)+B!A1*\"C4\"", "a", &rows).as_deref(), Some("SUM($C2:$C6)+B!A4*\"C4\""));
        assert_eq!(moved("SUM(B!A1:A2)+A1", "A", &rows).as_deref(), Some("SUM(B!A4:A5)+A1"));
        assert_eq!(moved("Z!A1", "A", &rows), None);
        assert!(cell_of("ABCD1").is_none() && cell_of("A0").is_none() && cell_of("1").is_none());
    }

    #[test]
    fn a_figure_saved_with_fewer_digits_is_the_same() {
        assert!(same(0.1 + 0.2, 0.3, SAVED, 0.0) && !same(0.3, 0.3000001, SAVED, 0.0));
        assert!(same(f64::NAN, f64::NAN, SAVED, 0.0) && !same(0.0, f64::NAN, SAVED, 1.0));
    }
}
