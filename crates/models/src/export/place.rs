//! Gives every cell of the model one place in the workbook. The tabs follow the screens.

use std::collections::HashMap;

use tieout_engine::{CellId, Kind};

use super::formula::Spot;
use crate::company::Book;
use crate::layout::{SheetId, Style};

pub struct Row {
    pub row: u32,
    pub label: String,
    pub style: Style,
    pub cells: Vec<(u16, CellId)>,
    /// The cell whose basis is written beside the row, and the column it goes in.
    pub basis: Option<(u16, CellId)>,
    /// How many of the leading value columns are actual results.
    pub actual: u16,
}

/// Column headings. Those from `actual` on are forecasts.
pub struct Head {
    pub row: u32,
    pub names: Vec<String>,
    pub actual: usize,
}

pub struct Page {
    pub id: Option<SheetId>,
    pub name: &'static str,
    pub heads: Vec<Head>,
    pub rows: Vec<Row>,
    /// First row with nothing on it.
    pub end: u32,
}

/// Rows of every tab: its title, what it holds, a gap, and the headings.
pub const HEAD: u32 = 3;
pub const WORKINGS: &str = "Workings";

pub struct Places {
    pub pages: Vec<Page>,
    pub home: HashMap<CellId, Spot>,
}

/// Tab number of the first page: the summary comes before it.
pub const FIRST: usize = 1;

pub fn place(b: &Book) -> Places {
    let mut pages: Vec<Page> = b.sheets.iter().filter(|s| !s.rows.is_empty()).map(page).collect();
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
    let rest = workings(b, &home);
    for r in &rest.rows {
        for &(col, c) in &r.cells {
            home.insert(c, Spot { sheet: pages.len() + FIRST, row: r.row, col });
        }
    }
    pages.push(rest);
    Places { pages, home }
}

fn page(s: &crate::layout::Sheet) -> Page {
    let mut heads = vec![];
    let mut rows: Vec<Row> = vec![];
    let mut at = HEAD;
    let list = s.terms.min(s.rows.len());
    if list > 0 {
        heads.push(Head { row: at, names: vec![], actual: 0 });
        at += 1;
    }
    for (i, r) in s.rows.iter().enumerate() {
        if i == list {
            if list > 0 {
                at += 2;
            }
            heads.push(Head { row: at, names: s.columns.clone(), actual: s.actual });
            at += 1;
        }
        let single = i < list || r.cells.len() == 1 && s.columns.len() > 1;
        if r.style == Style::Heading && !(i == 0 || i == list) {
            at += 1;
        }
        let cells: Vec<_> = r.cells.iter().enumerate().filter_map(|(j, c)| c.map(|c| (j as u16 + 1, c))).collect();
        let last = cells.last().map(|x| x.1);
        let beside = if single { 2 } else { s.columns.len() as u16 + 1 };
        // On the peers tab each column has its own basis, which the Sources tab gives.
        let basis = last.filter(|_| single || !matches!(s.id, SheetId::Peers | SheetId::Range)).map(|c| (beside, c));
        rows.push(Row { row: at, label: r.label.clone(), style: r.style, cells, basis, actual: if single { u16::MAX } else { s.actual as u16 } });
        at += 1;
    }
    Page { id: Some(s.id), name: s.title, heads, rows, end: at }
}

/// Steps of the calculation that no screen shows: by year, then by other company.
fn workings(b: &Book, home: &HashMap<CellId, Spot>) -> Page {
    let mut periods: Vec<&str> = vec!["", "LTM"];
    for s in b.sheets.iter().filter(|s| !matches!(s.id, SheetId::Peers | SheetId::Range)) {
        for c in &s.columns {
            if !periods.contains(&c.as_str()) {
                periods.push(c);
            }
        }
    }
    type Group<'a> = (Vec<((String, String), Vec<(&'a str, CellId)>)>, Vec<&'a str>);
    let (mut own, mut other): (Group, Group) = Default::default();
    for id in b.model.ids().filter(|c| !home.contains_key(c)) {
        let c = b.model.cell(id);
        let period = c.period.as_deref().unwrap_or("");
        let key = c.key.split('.').next().unwrap_or(&c.key).to_string();
        let (group, column, of) = if periods.contains(&period) {
            (&mut own, period, "")
        } else {
            let (who, year) = period.split_once(' ').unwrap_or((period, ""));
            (&mut other, who, year)
        };
        if !group.1.contains(&column) {
            group.1.push(column);
        }
        let name = (key, of.to_string());
        match group.0.iter_mut().find(|r| r.0 == name) {
            Some(r) => r.1.push((column, id)),
            None => group.0.push((name, vec![(column, id)])),
        }
    }
    own.1.sort_by_key(|p| periods.iter().position(|x| x == p));
    let mut page = Page { id: None, name: WORKINGS, heads: vec![], rows: vec![], end: HEAD };
    for (rows, columns) in [own, other] {
        if rows.is_empty() {
            continue;
        }
        if !page.rows.is_empty() {
            page.end += 2;
        }
        let names = columns.iter().map(|c| if c.is_empty() { "Once".to_string() } else { c.to_string() }).collect();
        page.heads.push(Head { row: page.end, names, actual: columns.len() });
        for ((_, year), cells) in rows {
            page.end += 1;
            let label = &b.model.cell(cells[0].1).label;
            let last = cells[cells.len() - 1].1;
            page.rows.push(Row {
                row: page.end,
                label: if year.is_empty() { label.clone() } else { format!("{label}, {year}") },
                style: Style::Line,
                cells: cells.into_iter().map(|(p, c)| (columns.iter().position(|x| *x == p).unwrap() as u16 + 1, c)).collect(),
                basis: Some((columns.len() as u16 + 1, last)),
                actual: u16::MAX,
            });
        }
        page.end += 1;
    }
    page
}
