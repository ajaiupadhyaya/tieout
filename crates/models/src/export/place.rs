//! Gives every cell of the model one place in the workbook. The tabs follow the screens.

use std::collections::HashMap;

use tieout_engine::{CellId, Kind, Model};

use super::formula::Spot;
use super::print::BESIDE;
use crate::company::Book;
use crate::layout::{FLOWS, RISK_OF_PEERS, Sheet, SheetId, Style};
use crate::rest::Rest;

/// Which way the formulas of a table run.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Table {
    /// Figures on their own, one under another.
    Single,
    /// A column for each year: one formula along the row.
    Years,
    /// A row for each company, rating or method: one formula down the column.
    Down,
}

pub struct Row {
    pub row: u32,
    pub label: String,
    pub style: Style,
    pub cells: Vec<(u16, CellId)>,
    /// The cell whose basis is written beside the row, and the column it goes in.
    pub basis: Option<(u16, CellId)>,
    /// The last column of actual results. Those after it are forecasts.
    pub actual: u16,
    pub table: Table,
}

/// Column headings.
pub struct Head {
    pub row: u32,
    /// What the rows below are, if the tab has more than one table.
    pub title: String,
    /// Column, words, and whether it is a forecast.
    pub names: Vec<(u16, String, bool)>,
    /// Whether the words are too long for one line.
    pub wrap: bool,
}

pub struct Page {
    pub id: Option<SheetId>,
    pub name: &'static str,
    pub heads: Vec<Head>,
    pub rows: Vec<Row>,
    /// First row with nothing on it.
    pub end: u32,
}

/// Rows of every tab: its title, what it holds, the checks, and the headings.
pub const HEAD: u32 = 3;
pub const WORKINGS: &str = "Workings";
pub const INTEREST: &str = "Interest";
pub const CASES: &str = "Cases";

/// How often a loop is worked through. Eleven is the most any test company needs, stressed or not,
/// for a further pass to change nothing.
pub const PASSES: usize = 12;

/// Rows under one line of years before the next part of the table names them again.
const AGAIN: u32 = 25;

/// Loops of one kind, one for each year, written out pass by pass.
pub struct Group {
    /// The key of each line without its year, and whether it closes the loop.
    pub lines: Vec<(String, bool)>,
    /// The loop of each year, and the column of that year.
    pub loops: Vec<(u16, Vec<CellId>)>,
    pub top: u32,
}

impl Group {
    /// Which of the lines that close the loop this is.
    fn closing(&self, line: usize) -> u32 {
        self.lines[..line].iter().filter(|l| l.1).count() as u32
    }
    fn closings(&self) -> u32 {
        self.closing(self.lines.len())
    }
    /// Where the first guess at a closing line is.
    pub fn guess(&self, line: usize) -> u32 {
        self.top + 1 + self.closing(line)
    }
    /// The heading of a pass, counted from zero.
    pub fn pass(&self, k: usize) -> u32 {
        self.top + 1 + self.closings() + (k * (self.lines.len() + 1)) as u32
    }
    pub fn line(&self, k: usize, line: usize) -> u32 {
        self.pass(k) + 1 + line as u32
    }
    /// How far a closing line moved in the last pass.
    pub fn moved(&self, line: usize) -> u32 {
        self.pass(PASSES) + 1 + self.closing(line)
    }
    pub fn end(&self) -> u32 {
        self.moved(self.lines.len())
    }
}

/// Where a cell of a loop is within its group.
#[derive(Clone, Copy)]
pub struct Member {
    pub group: usize,
    pub line: usize,
    pub closes: bool,
    pub col: u16,
}

pub struct Places {
    pub pages: Vec<Page>,
    pub home: HashMap<CellId, Spot>,
    /// Every year of the forecast tabs, in the order of their columns. The first is column B.
    pub ruler: Vec<String>,
    pub groups: Vec<Group>,
    pub members: HashMap<CellId, Member>,
    /// Where a tab shows a cell that lives on another, by tab. The first place, if there are several.
    pub shown: HashMap<(usize, CellId), Spot>,
    /// Cells on their own rather than in a table.
    pub single: std::collections::HashSet<CellId>,
}

/// Tab number of the first page: the summary comes before it.
pub const FIRST: usize = 1;

/// A key without its period.
pub fn stem(key: &str) -> &str {
    key.split('.').next().unwrap_or(key)
}

pub fn place(b: &Book) -> Places {
    let ruler = ruler(b);
    let cases = Page { id: None, name: CASES, heads: vec![], rows: vec![], end: HEAD };
    let mut sheets = b.sheets.clone();
    // A page of paper has room for what the screen shows one key away.
    bring(&mut sheets, FLOWS, SheetId::Forecast, SheetId::Value);
    bring(&mut sheets, RISK_OF_PEERS, SheetId::Peers, SheetId::Capital);
    let mut pages: Vec<Page> = std::iter::once(cases).chain(sheets.iter().filter(|s| !s.rows.is_empty()).map(|s| page(s, &ruler))).collect();
    let mut home = HashMap::new();
    // An assumption belongs with the levers if it is one of them. All else is where it is first shown.
    let levers = pages.iter().position(|p| p.id == Some(SheetId::Value));
    for (i, only) in levers.map(|i| (i, true)).into_iter().chain((0..pages.len()).map(|i| (i, false))) {
        for r in &pages[i].rows {
            for &(col, c) in &r.cells {
                if !only || b.model.cell(c).kind == Kind::Input {
                    home.entry(c).or_insert(Spot { sheet: i + FIRST, row: r.row, col });
                }
            }
        }
    }
    let (groups, members, end) = groups(&b.model, &ruler, b.rest.as_ref());
    if !groups.is_empty() {
        pages.push(Page { id: None, name: INTEREST, heads: vec![], rows: vec![], end });
    }
    let rest = workings(b, &home, &ruler);
    for r in &rest.rows {
        for &(col, c) in &r.cells {
            home.insert(c, Spot { sheet: pages.len() + FIRST, row: r.row, col });
        }
    }
    pages.push(rest);
    let single = pages
        .iter()
        .enumerate()
        .flat_map(|(i, p)| p.rows.iter().filter(|r| r.table == Table::Single).flat_map(move |r| r.cells.iter().map(move |&(col, c)| (c, Spot { sheet: i + FIRST, row: r.row, col }))))
        .filter(|(c, at)| home[c] == *at)
        .map(|x| x.0)
        .collect();
    let mut shown = HashMap::new();
    for (i, p) in pages.iter().enumerate() {
        for r in p.rows.iter().filter(|r| r.table == Table::Years) {
            for &(col, c) in &r.cells {
                shown.entry((i + FIRST, c)).or_insert(Spot { sheet: i + FIRST, row: r.row, col });
            }
        }
    }
    Places { pages, home, ruler, groups, members, shown, single }
}

/// The years of the forecast, and any later one that another tab adds.
fn ruler(b: &Book) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let timed = b.sheets.iter().filter(|s| !matches!(s.id, SheetId::Filings | SheetId::Stub | SheetId::Peers | SheetId::Range));
    let (first, rest): (Vec<_>, Vec<_>) = timed.partition(|s| s.id == SheetId::Forecast);
    for c in first.into_iter().chain(rest).flat_map(|s| &s.columns) {
        if !out.contains(c) {
            out.push(c.clone());
        }
    }
    out
}

/// Moves the part under a heading to the end of another tab, with its columns.
fn bring(sheets: &mut [Sheet], heading: &str, from: SheetId, to: SheetId) {
    let find = |id| sheets.iter().position(|s: &Sheet| s.id == id);
    let Some((from, to)) = find(from).zip(find(to)) else { return };
    let s = &mut sheets[from];
    let Some(start) = s.rows.iter().position(|r| r.style == Style::Heading && r.label == heading) else { return };
    let end = s.rows[start + 1..].iter().position(|r| r.style == Style::Heading).map_or(s.rows.len(), |n| start + 1 + n);
    let mut rows: Vec<_> = s.rows.drain(start..end).collect();
    let names = std::mem::take(&mut rows[0].names);
    let (columns, actual) = if names.is_empty() { (s.columns.clone(), s.actual) } else { (names.into_iter().map(|n| n.1).collect(), usize::MAX) };
    let s = &mut sheets[to];
    (s.terms, s.columns, s.actual) = (s.rows.len(), columns, actual);
    s.rows.extend(rows);
}

fn page(s: &Sheet, ruler: &[String]) -> Page {
    let timed = !matches!(s.id, SheetId::Filings | SheetId::Stub | SheetId::Peers | SheetId::Range) && s.columns.iter().all(|c| ruler.contains(c));
    let at_col = |j: usize| if timed { ruler.iter().position(|r| *r == s.columns[j]).expect("every year is on the ruler") as u16 + 1 } else { j as u16 + 1 };
    let table = if !timed && s.id != SheetId::Filings { Table::Down } else { Table::Years };
    let actual = if s.actual == 0 { 0 } else { at_col(s.actual.min(s.columns.len()).max(1) - 1) };
    let mut heads = vec![];
    let mut rows: Vec<Row> = vec![];
    let mut at = HEAD;
    let list = s.terms.min(s.rows.len());
    if list > 0 {
        heads.push(Head { row: at, title: String::new(), names: vec![], wrap: false });
        at += 1;
    }
    for (i, r) in s.rows.iter().enumerate() {
        if i == list {
            if list > 0 {
                at += 2;
            }
            let names = s.columns.iter().enumerate().map(|(j, c)| (at_col(j), c.clone(), j >= s.actual)).collect();
            heads.push(Head { row: at, title: String::new(), names, wrap: table == Table::Down && s.id != SheetId::Range });
            at += 1;
        }
        if !r.names.is_empty() {
            heads.push(Head { row: at + 1, title: String::new(), names: r.names.iter().enumerate().map(|(j, n)| (at_col(j), n.1.clone(), false)).collect(), wrap: true });
        }
        let single = i < list || r.cells.len() == 1 && s.columns.len() > 1;
        if r.style == Style::Heading && !(i == 0 || i == list) {
            at += 1;
            // A long table below single figures names its years again, on the screen and on paper.
            // One that has the tab to itself keeps them in sight.
            if let Some(last) = heads.last().filter(|h| timed && list > 0 && i > list && at > h.row + AGAIN) {
                let names = last.names.clone();
                heads.push(Head { row: at, title: String::new(), names, wrap: false });
            }
        }
        let cells: Vec<_> = r.cells.iter().enumerate().filter_map(|(j, c)| c.map(|c| (if single { 1 } else { at_col(j) }, c))).collect();
        let last = cells.last().map(|x| x.1);
        let beside = match (single, timed) {
            (true, _) => 2,
            // Out of the way of what is printed, unless the tab has nothing but years.
            (_, true) if list > 0 => (ruler.len() as u16 + 1).max(BESIDE),
            (_, true) => ruler.len() as u16 + 1,
            _ => s.columns.len() as u16 + 1,
        };
        // On the peers tab each column has its own basis, which the Sources tab gives.
        let basis = last.filter(|_| single || table == Table::Years).map(|c| (beside, c));
        rows.push(Row { row: at, label: r.label.clone(), style: r.style, cells, basis, actual: if single { u16::MAX } else { actual }, table: if single { Table::Single } else { table } });
        at += 1;
    }
    Page { id: Some(s.id), name: s.title, heads, rows, end: at }
}

/// The loops of the model by kind, and the end of the tab they are written out on.
fn groups(m: &Model, ruler: &[String], rest: Option<&Rest>) -> (Vec<Group>, HashMap<CellId, Member>, u32) {
    let mut out: Vec<Group> = vec![];
    for cells in m.loops() {
        let closing = cells.iter().find(|&&c| m.cell(c).loop_start().is_some()).expect("a loop has a cell that closes it");
        // The months left of a year that is partly reported stand under that year.
        let period = m.cell(*closing).period.as_deref();
        let (kind, year) = (stem(&m.cell(*closing).key), rest.filter(|r| period == Some(&r.left)).map_or(period, |r| Some(&r.year)));
        let col = ruler.iter().position(|r| Some(r.as_str()) == year).expect("a loop belongs to a year") as u16 + 1;
        match out.iter_mut().find(|g| g.lines.iter().any(|l| l.1 && l.0 == kind)) {
            Some(g) => g.loops.push((col, cells)),
            None => out.push(Group { lines: vec![(kind.to_string(), true)], loops: vec![(col, cells)], top: 0 }),
        }
    }
    // The years stand once, above every pass.
    let (mut members, mut top) = (HashMap::new(), HEAD + 1);
    for (i, g) in out.iter_mut().enumerate() {
        // The fullest year gives the order of the lines. What only another year has comes after.
        let mut lines: Vec<(String, bool)> = vec![];
        let mut years: Vec<&Vec<CellId>> = g.loops.iter().map(|l| &l.1).collect();
        years.sort_by_key(|l| std::cmp::Reverse(l.len()));
        for &c in years.into_iter().flatten() {
            let line = (stem(&m.cell(c).key).to_string(), m.cell(c).loop_start().is_some());
            if !lines.contains(&line) {
                lines.push(line);
            }
        }
        lines.sort_by_key(|l| l.1); // what closes the loop is worked out last
        g.lines = lines;
        g.top = top;
        top = g.end() + 2;
        for (col, cells) in &g.loops {
            for &c in cells {
                let line = g.lines.iter().position(|l| l.0 == stem(&m.cell(c).key)).expect("it was just listed");
                members.insert(c, Member { group: i, line, closes: g.lines[line].1, col: *col });
            }
        }
    }
    (out, members, top)
}

/// Steps of the calculation that no screen shows: figures on their own, then by year, then by
/// company. A company has a row, as on the peers tab, so that one formula serves them all.
fn workings(b: &Book, home: &HashMap<CellId, Spot>, ruler: &[String]) -> Page {
    let filed: Vec<&str> = b.sheets.iter().filter(|s| s.id == SheetId::Filings).flat_map(|s| s.columns.iter().map(String::as_str)).chain(["LTM"]).collect();
    let mut once: Vec<CellId> = vec![];
    // Lines by year: those on the ruler, and older or shorter periods.
    let mut by_year: [Vec<(&str, Vec<(usize, CellId)>)>; 2] = [vec![], vec![]];
    struct Family<'a> {
        name: String,
        title: String,
        /// Key and year of each column.
        columns: Vec<(&'a str, &'a str)>,
        cells: Vec<(&'a str, (&'a str, &'a str), CellId)>,
    }
    let mut families: Vec<Family> = vec![];
    for id in b.model.ids().filter(|c| !home.contains_key(c)) {
        let c = b.model.cell(id);
        let key = stem(&c.key);
        let period = c.period.as_deref().unwrap_or("");
        let spot = [ruler.iter().position(|r| r == period), filed.iter().position(|r| *r == period)];
        if period.is_empty() {
            once.push(id);
        } else if let Some(which) = spot.iter().position(Option::is_some) {
            let col = spot[which].expect("it was just found");
            match by_year[which].iter_mut().find(|r| r.0 == key) {
                Some(r) => r.1.push((col, id)),
                None => by_year[which].push((key, vec![(col, id)])),
            }
        } else {
            // A company without a ticker goes by a name with a space in it.
            let (who, year) = period.rsplit_once(' ').filter(|(_, y)| y.starts_with("FY") || *y == "LTM").unwrap_or((period, ""));
            let of = key.strip_prefix("Other").or(key.strip_prefix("Restated")).filter(|_| !year.is_empty());
            let (name, title) = match of {
                Some(f) => (f, format!("Other companies: {}", crate::comps::name_of(f))),
                None if key.starts_with("Rating") => ("Rating", "Rating scale: the least interest cover for each rating".into()),
                None if key.starts_with("Fit") => ("Fit", "Peers: growth against EV ÷ EBITDA".into()),
                None if key == "LaterYear" => (key, "Other companies: part of each year that is in their later fiscal year".into()),
                None => ("", "Other companies: figures as filed and at market".into()),
            };
            if !families.iter().any(|f| f.name == name) {
                families.push(Family { name: name.into(), title, columns: vec![], cells: vec![] });
            }
            let f = families.iter_mut().find(|f| f.name == name).expect("it was just added");
            if !f.columns.contains(&(key, year)) {
                f.columns.push((key, year));
            }
            f.cells.push((who, (key, year), id));
        }
    }

    let mut page = Page { id: None, name: WORKINGS, heads: vec![], rows: vec![], end: HEAD };
    let label = |c: CellId| b.model.cell(c).label.clone();
    let start = |page: &mut Page, title: &str, names: Vec<(u16, String, bool)>, wrap: bool| {
        if !page.rows.is_empty() {
            page.end += 2;
        }
        page.heads.push(Head { row: page.end, title: title.into(), names, wrap });
        page.end += 1;
    };
    if !once.is_empty() {
        start(&mut page, "Single figures", vec![], false);
        for c in once {
            page.rows.push(Row { row: page.end, label: label(c), style: Style::Line, cells: vec![(1, c)], basis: Some((2, c)), actual: u16::MAX, table: Table::Single });
            page.end += 1;
        }
    }
    for (which, lines) in by_year.into_iter().enumerate() {
        if lines.is_empty() {
            continue;
        }
        // The ruler keeps its place. Of the other periods, only those in use have a column.
        let mut used: Vec<usize> = if which == 0 { (0..ruler.len()).collect() } else { lines.iter().flat_map(|l| l.1.iter().map(|x| x.0)).collect() };
        used.sort_unstable();
        used.dedup();
        let col = |p: usize| used.iter().position(|&u| u == p).expect("it is in use") as u16 + 1;
        let name = |p: usize| if which == 0 { ruler[p].clone() } else { filed[p].to_string() };
        let names = used.iter().map(|&p| (col(p), name(p), which == 0 && name(p).ends_with('E'))).collect();
        start(&mut page, if which == 0 { "By year" } else { "Older years and part years" }, names, false);
        let beside = (used.len() as u16 + 1).max(BESIDE);
        let actual = if which == 0 { ruler.iter().filter(|r| !r.ends_with('E')).count() as u16 } else { u16::MAX };
        for (_, mut cells) in lines {
            cells.sort_by_key(|x| x.0);
            let last = cells[cells.len() - 1].1;
            let cells = cells.into_iter().map(|(p, c)| (col(p), c)).collect();
            page.rows.push(Row { row: page.end, label: label(last), style: Style::Line, cells, basis: Some((beside, last)), actual, table: Table::Years });
            page.end += 1;
        }
    }
    for mut f in families {
        // Their own years first, then this company's.
        if !f.name.is_empty() {
            f.columns.sort_by_key(|&(k, y)| (k.starts_with("Restated"), y));
        }
        let words = |&(key, year): &(&str, &str)| match (key.starts_with("Other"), year) {
            (_, "") => label(f.cells.iter().find(|c| c.1 == (key, "")).expect("a column has a cell").2),
            (true, y) => format!("Their {y}"),
            (false, y) => format!("In {}'s {y}", b.ticker),
        };
        let names = f.columns.iter().enumerate().map(|(j, c)| (j as u16 + 1, words(c), false)).collect();
        start(&mut page, &f.title, names, true);
        let mut who: Vec<&str> = vec![];
        for c in &f.cells {
            if !who.contains(&c.0) {
                who.push(c.0);
            }
        }
        for w in who {
            let mut cells: Vec<_> = f.cells.iter().filter(|c| c.0 == w).map(|c| (f.columns.iter().position(|x| *x == c.1).expect("every cell has a column") as u16 + 1, c.2)).collect();
            cells.sort_by_key(|x| x.0);
            page.rows.push(Row { row: page.end, label: w.into(), style: Style::Line, cells, basis: None, actual: u16::MAX, table: Table::Down });
            page.end += 1;
        }
    }
    page
}
