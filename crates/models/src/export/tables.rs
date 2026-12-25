//! Tables across two assumptions, which Excel fills by running the whole model again.
//!
//! A table varies a cell beside each lever rather than the lever, because Excel changes that cell
//! while it fills the table: nothing the table shows, its own headings least of all, may depend on
//! it. Such a cell has to be on the tab of its table, so a lever has one for every tab with tables.

use rust_xlsxwriter::{DataValidation, DataValidationRule, Format, FormatAlign, FormatBorder, Worksheet};
use tieout_engine::{CellId, Unit};

use super::formula::{Spot, letters};
use super::place::FIRST;
use super::{AMBER, BAND, BLUE, DataTable, Export, ExportError, Setting, color, held, live, plain, quiet, strong};
use crate::grids::{Axis, Down, Grid};

/// Rows a table takes up, with its headings and a gap.
const ROWS: u32 = 9;
/// Column of the headings of the table on the right of a pair.
const RIGHT: u16 = 7;

pub struct Placed {
    pub grid: Grid,
    pub sheet: usize,
    pub top: u32,
    pub left: u16,
}

impl Placed {
    /// The cell in the middle, where nothing is changed.
    pub fn middle(&self, tab: &str) -> String {
        format!("{tab}!{}{}", letters(self.left + 3), self.top + 6)
    }
}

impl Export<'_> {
    /// Finds room for every table below what its tab holds, in pairs, and for the cells they vary.
    /// The formulas are written first, and they read those cells, so this has to be known before.
    pub(super) fn plan_tables(&mut self) {
        for grid in self.m.grids() {
            let Some(i) = self.page_of(grid.sheet) else { continue };
            let sheet = i + FIRST;
            let before = self.grids.iter().filter(|g| g.sheet == sheet).count() as u32;
            self.grids.push(Placed { grid, sheet, top: self.places.pages[i].end + 1 + before / 2 * ROWS, left: if before % 2 == 0 { 0 } else { RIGHT } });
        }
        // Below the last table of a tab, a cell for each lever its tables vary.
        for sheet in 0..self.names.len() {
            let here: Vec<&Placed> = self.grids.iter().filter(|g| g.sheet == sheet).collect();
            let Some(last) = here.last() else { continue };
            let row = last.top + ROWS + 2;
            let mut levers: Vec<CellId> = vec![];
            for g in here {
                let down = if let Down::Lever(a) = &g.grid.down { Some(a.lever) } else { None };
                for c in down.into_iter().chain([g.grid.over.lever]) {
                    if !levers.contains(&c) {
                        levers.push(c);
                    }
                }
            }
            for (row, c) in (row..).zip(levers) {
                self.steps.entry(c).or_default().push(Spot { sheet, row, col: 1 });
            }
        }
    }

    /// The cell a lever's tables vary on one tab.
    fn step(&self, lever: CellId, sheet: usize) -> Spot {
        self.steps[&lever].iter().copied().find(|s| s.sheet == sheet).expect("every table has the cells it varies")
    }

    /// Writes the tables of one tab, and below them the cells they vary.
    pub(super) fn sensitivities(&mut self, w: &mut Worksheet, sheet: usize) -> Result<(), ExportError> {
        let all: Vec<Placed> = std::mem::take(&mut self.grids);
        for g in all.iter().filter(|g| g.sheet == sheet) {
            self.papers[sheet].table(g.top);
            self.papers[sheet].holds(g.top + ROWS + 1, g.left + 5);
            self.grid(w, g)?;
        }
        if let Some(last) = all.iter().filter(|g| g.sheet == sheet).last() {
            let note = last.top + ROWS;
            w.write_with_format(note, 0, "Excel fills these tables by running the whole model again, and they follow every change.", &quiet())?;
            w.write_with_format(note + 1, 0, "Varied by Excel while it fills them. Leave at zero", &quiet())?;
        }
        let mut steps: Vec<(Spot, CellId)> = self.steps.iter().flat_map(|(&c, v)| v.iter().map(move |&s| (s, c))).filter(|x| x.0.sheet == sheet).collect();
        steps.sort_by_key(|x| x.0.row); // the same model gives the same file
        for (spot, lever) in steps {
            self.papers[sheet].holds(spot.row, 1);
            let label = self.m.model.cell(lever).label.clone();
            self.zero(w, spot, &label)?;
        }
        self.grids = all;
        Ok(())
    }

    /// A cell for Excel alone.
    pub(super) fn zero(&mut self, w: &mut Worksheet, at: Spot, label: &str) -> Result<(), ExportError> {
        let rule = DataValidation::new()
            .allow_decimal_number(DataValidationRule::EqualTo(0.0))
            .set_error_title("Leave this at zero")?
            .set_error_message("The tables on this tab use this cell. To change the assumption, change it where it is marked in yellow.")?;
        w.write_with_format(at.row, 0, label, &quiet().set_indent(1))?;
        w.write_with_format(at.row, at.col, 0.0, &quiet().set_num_format("0"))?;
        self.settings.push(Setting { at, about: "a cell that only Excel uses, to fill its tables".into() });
        w.add_data_validation(at.row, at.col, at.row, at.col, &rule)?;
        Ok(())
    }

    fn grid(&mut self, w: &mut Worksheet, p: &Placed) -> Result<(), ExportError> {
        let (m, s, g, here) = (self.m, self.s, &p.grid, p.sheet);
        let (top, left) = (p.top, p.left);
        let at = |row: u32, col: u16| format!("{}{}", letters(col), row + 1);
        let right = |f: Format| f.set_align(FormatAlign::Right);
        w.write_with_format(top, left, g.title.as_str(), &strong().set_font_color(color(AMBER)))?;

        // The headings are steps, so the table stays around the plan when a lever is changed. The
        // line above shows where that is.
        let Axis { lever, steps } = &g.over;
        let level = m.level(*lever);
        let unit = m.model.cell(*lever).unit;
        w.write_with_format(top + 1, left, if left == 0 { m.model.cell(level).label.as_str() } else { "" }, &right(quiet()))?;
        let axis = |f: &str| right(strong().set_font_color(color(BLUE)).set_num_format(f));
        let step = |row, col| Setting { at: Spot { sheet: here, row, col }, about: format!("a step of the table {}", g.title) };
        for (k, d) in (left + 1..).zip(steps) {
            self.settings.push(step(top + 2, k));
            let home = self.places.home[&level];
            let tab = if home.sheet == here { String::new() } else { format!("{}!", self.names[home.sheet]) };
            let text = format!("{tab}{}+{}", home.fixed(), at(top + 2, k));
            w.write_with_format(top + 1, k, live(text, held(unit, self.get(level) + d)), &quiet().set_num_format(self.number(unit)))?;
            w.write_with_format(top + 2, k, held(unit, *d), &axis(&change(unit, "")).set_border_bottom(FormatBorder::Thin))?;
        }

        let first = top + 3;
        let over = self.step(*lever, here).cell();
        let noun = g.title.rsplit(": ").next().and_then(|t| t.split(" × ").next()).unwrap_or_default();
        let vary = match &g.down {
            Down::Lever(a) => {
                let corner = live(self.cell(here, g.result), self.get(g.result));
                w.write_with_format(top + 2, left, corner, &right(quiet().set_num_format("\"Change →\"")))?;
                let unit = m.model.cell(a.lever).unit;
                let f = axis(&change(unit, if left == 0 { noun } else { "" }));
                for (row, d) in (first..).zip(a.steps) {
                    self.settings.push(step(row, left));
                    w.write_with_format(row, left, held(unit, d), &f)?;
                }
                format!("dt2D=\"1\" dtr=\"1\" r1=\"{over}\" r2=\"{}\"", self.step(a.lever, here).cell())
            }
            Down::Years(rows) | Down::Lines(rows) => {
                w.write_with_format(top + 2, left, "Change →", &right(quiet()))?;
                for (row, (name, c)) in (first..).zip(rows) {
                    // The figure as it stands, with its name in its place. The column on the right is narrow.
                    let words = match &g.down {
                        _ if left > 0 => format!("\"{name}\""),
                        Down::Years(_) => format!("\"Sold in {name}\""),
                        _ => format!("\"{}\"", m.model.cell(*c).label),
                    };
                    w.write_with_format(row, left, live(self.cell(here, *c), held(m.model.cell(*c).unit, self.get(*c))), &right(strong().set_num_format(format!("{words};{words};{words}"))))?;
                }
                format!("dt2D=\"0\" dtr=\"1\" r1=\"{over}\"")
            }
        };

        let figures = m.table(s, g);
        for (i, line) in figures.iter().enumerate() {
            let unit = m.model.cell(g.shows(i)).unit;
            let f = plain().set_num_format(self.number(unit));
            for (j, v) in line.iter().enumerate() {
                let f = if g.stands(i, j) { f.clone().set_bold().set_background_color(color(BAND)) } else { f.clone() };
                self.table_cell(w, first + i as u32, left + 1 + j as u16, held(unit, *v), &f)?;
            }
        }
        let end = first + figures.len() as u32 - 1;
        self.tables.push(DataTable {
            sheet: here,
            first: at(first, left + 1),
            rest: (first..=end).flat_map(|r| (left + 1..left + 6).map(move |c| at(r, c))).skip(1).collect(),
            formula: format!("<f t=\"dataTable\" ref=\"{}:{}\" {vary}/>", at(first, left + 1), at(end, left + 5)),
        });
        Ok(())
    }

    /// One cell of a table of the value tab, for the range: the cell and its figure.
    pub(super) fn far(&self, title: &str, row: usize, col: usize) -> Option<(String, f64)> {
        let p = self.grids.iter().find(|p| p.grid.title.starts_with(title))?;
        let v = self.m.table(self.s, &p.grid)[row][col];
        Some((format!("{}!{}{}", self.names[p.sheet], letters(p.left + 1 + col as u16), p.top + 4 + row as u32), v))
    }
}

/// How a step is shown. The middle one is none.
fn change(unit: Unit, of: &str) -> String {
    let figure = match unit {
        Unit::Percent => "0.0%",
        Unit::Multiple => "0.0\"x\"",
        _ => "#,##0",
    };
    let (on, none) = if of.is_empty() {
        ("_)".to_string(), "as modelled\"_)".to_string())
    } else {
        let mut start = of.chars();
        let name: String = start.next().into_iter().flat_map(char::to_uppercase).chain(start).collect();
        (format!("\" on the {of}\""), format!("{name} as modelled\""))
    };
    format!("+{figure}{on};-{figure}{on};\"{none}")
}
