//! The tab that chooses the case: what each one assumes, side by side, and what each one gives.
//! One number says which case is on show, and every tab reads that case's figures from here.

use std::collections::{HashMap, HashSet};

use rust_xlsxwriter::{Format, FormatAlign, FormatBorder, Formula, Worksheet};
use tieout_engine::{CellId, Kind};

use super::formula::{Spot, letters};
use super::print::BESIDE;
use super::place::{CASES, FIRST, HEAD, Places, stem};
use super::{AMBER, CHOSEN, DataTable, Export, ExportError, GREEN, Ink, Look, color, held, live, plain, quiet, said, strong};
use crate::cases::Case;
use crate::company::CompanyModel;
use crate::layout::Style;

/// The case chosen on the Summary, the case that leads to, its name, and the cell a table tries cases with.
const CHOICE: u32 = HEAD + 1;
const LIVE: u32 = HEAD + 2;
const NAME: u32 = HEAD + 3;
/// The table that compares the cases. Its names, then their numbers, then its lines.
const COMPARED: u32 = HEAD + 5;

/// Where everything that differs by case stands on its tab.
pub struct Layout {
    pub sheet: usize,
    /// Figures on their own, a column for each case.
    single: Vec<(u32, CellId)>,
    /// Lines by year, a row for each case under the one in use.
    yearly: Vec<(u32, Vec<(u16, CellId)>)>,
    /// Row of the heading above the single figures, and above what the cases are based on.
    assumed: u32,
    based: u32,
    /// The cell in use for each figure that differs by case.
    pub live: HashMap<CellId, Spot>,
    trial: u32,
}

impl Layout {
    pub fn new(m: &CompanyModel, cases: &[Case], places: &Places, by_case: Option<&HashSet<CellId>>) -> Layout {
        let sheet = places.pages.iter().position(|p| p.name == CASES).expect("the cases have a tab") + FIRST;
        let differs = |c: CellId| {
            let x = |i: usize| m.model.get(&cases[i].state, c);
            (1..cases.len()).any(|i| x(i) != x(0) && !(x(i).is_nan() && x(0).is_nan()))
        };
        let column = |c: CellId| {
            let cell = m.model.cell(c);
            let year = cell.period.as_deref().filter(|_| cell.kind == Kind::Input)?;
            places.ruler.iter().position(|r| r == year).map(|i| i as u16 + 1)
        };
        let (mut once, mut lines): (Vec<CellId>, Vec<&str>) = (vec![], vec![]);
        for c in m.model.ids().filter(|&c| m.model.cell(c).kind != Kind::Formula) {
            // Growth and margin are what cases are for, so they are here even when all agree.
            let here = by_case.map_or_else(|| differs(c) || c == m.keys.growth_shift || c == m.keys.margin_shift, |all| all.contains(&c));
            if !here {
                continue;
            }
            let key = stem(&m.model.cell(c).key);
            match column(c) {
                Some(_) if lines.contains(&key) => {}
                Some(_) => lines.push(key),
                None => once.push(c),
            }
        }
        // In the order of the model, whichever year it was that differed.
        lines.sort_by_key(|key| m.model.ids().position(|c| stem(&m.model.cell(c).key) == *key));
        let mut live = HashMap::new();
        let assumed = COMPARED + 2 + m.compared().len() as u32 + 1;
        let mut row = assumed;
        let mut single = vec![];
        for c in once {
            row += 1;
            live.insert(c, Spot { sheet, row, col: 1 });
            single.push((row, c));
        }
        row += 2;
        let mut yearly = vec![];
        for key in lines {
            // All years of the line, so that it has one formula where it is read.
            let cells: Vec<(u16, CellId)> = m.model.ids().filter(|&c| stem(&m.model.cell(c).key) == key).filter_map(|c| Some((column(c)?, c))).collect();
            live.extend(cells.iter().map(|&(col, c)| (c, Spot { sheet, row: row + 1, col })));
            yearly.push((row, cells));
            row += 3 + cases.len() as u32;
        }
        Layout { sheet, single, yearly, assumed, based: row, live, trial: row + cases.len() as u32 + 2 }
    }
}

impl Export<'_> {
    /// What a case was before it was changed. The user's own have nothing to go back to.
    fn case_was(&self, i: usize, c: CellId) -> Option<f64> {
        let opened = |all: &[Case]| all.get(i).filter(|d| d.name == self.cases[i].name).map(|d| self.m.model.get(&d.state, c));
        let (was, around) = (opened(&self.opened[0])?, opened(&self.opened[1])?);
        let now = self.m.model.get(&self.cases[i].state, c);
        let same = |x: f64| now == x || now.is_nan() && x.is_nan();
        // A case that follows from a changed plan is not itself a change.
        (!same(was) && (i == 0 || !same(around))).then_some(was)
    }

    /// Every change made to a case in the app: the case, the figure and what it was.
    pub(super) fn case_edits(&self) -> Vec<(usize, CellId, f64)> {
        let mut all: Vec<CellId> = self.layout.live.keys().copied().collect();
        all.sort_unstable_by_key(|c| c.index());
        all.into_iter().flat_map(|c| (0..self.cases.len()).filter_map(move |i| Some((i, c, self.case_was(i, c)?)))).collect()
    }

    /// The name of the case in use, as a cell another tab can read.
    pub(super) fn case_name(&self, here: usize) -> String {
        let spot = Spot { sheet: self.layout.sheet, row: NAME, col: 1 };
        if here == spot.sheet { spot.cell() } else { format!("{CASES}!{}", spot.cell()) }
    }

    /// The number of the case in use, as a cell another tab can read.
    pub(super) fn case_in_use(&self, here: usize) -> String {
        let spot = Spot { sheet: self.layout.sheet, row: LIVE, col: 1 };
        if here == spot.sheet { spot.cell() } else { format!("{CASES}!{}", spot.cell()) }
    }

    /// The name of a case where a person can change it, for another tab.
    pub(super) fn case_header(&self, i: u16) -> String {
        format!("{CASES}!{}{}", letters(2 + i), COMPARED + 1)
    }

    /// One figure of one case: typed, so an assumption.
    fn case_cell(&mut self, w: &mut Worksheet, row: u32, col: u16, c: CellId, i: usize) -> Result<(), ExportError> {
        let unit = self.m.model.cell(c).unit;
        let f = self.look(Look { unit, ink: Ink::Assumption, style: Style::Line, forecast: false, odd: false, dollar: false });
        self.table_cell(w, row, col, held(unit, self.m.model.get(&self.cases[i].state, c)), &f)?;
        self.only_numbers(w, row, col, c)
    }

    /// Where a compared figure is, its columns for the cases, and the number of the case on show.
    pub(super) fn compared_at(&self, c: CellId) -> (String, String, String) {
        let row = COMPARED + 3 + self.m.compared().iter().position(|&x| x == c).expect("the value is compared") as u32;
        let last = letters(1 + self.cases.len() as u16);
        (format!("{CASES}!B{row}"), format!("{CASES}!C{row}:{last}{row}"), format!("{CASES}!B{}", LIVE + 1))
    }

    /// The name of a case, and a compared figure of it, as cells of the Cases tab.
    pub(super) fn case_at(&self, i: usize, c: CellId) -> [Spot; 2] {
        let line = self.m.compared().iter().position(|&x| x == c).expect("the value is compared") as u32;
        [COMPARED, COMPARED + 2 + line].map(|row| Spot { sheet: self.layout.sheet, row, col: 2 + i as u16 })
    }

    pub(super) fn choose(&mut self, w: &mut Worksheet) -> Result<(), ExportError> {
        let (m, cases, sheet) = (self.m, self.cases, self.layout.sheet);
        let n = cases.len() as u16;
        let last = letters(1 + n);
        self.title(w, &format!("{CASES}: {}", m.name), "Change what each one assumes, and compare them. US$ and shares in millions, except per share")?;
        w.set_column_width(0, 46)?;
        w.set_column_range_width(1, 30, 12.5)?;
        self.status(w, sheet)?;
        self.back(w)?;
        let heading = strong().set_font_color(color(AMBER));
        let count = |f: Format| f.set_num_format("0_)");
        let trial = Spot { sheet, row: self.layout.trial, col: 1 };

        w.write_with_format(HEAD, 0, "The case on show", &heading)?;
        w.write_with_format(CHOICE, 0, "Case to show", &plain().set_indent(1))?;
        let link = count(plain()).set_font_color(color(GREEN)).set_bold();
        w.write_with_format(CHOICE, 1, live(format!("{}!{}", self.names[0], CHOSEN.cell()), (self.live + 1) as f64), &link)?;
        self.go(w, CHOICE, 2, 0, CHOSEN, "Chosen on the Summary, at the top. Every tab follows, and says which case it shows")?;
        w.write_with_format(LIVE, 0, "Case in use", &plain().set_indent(1))?;
        let (choice, trial_cell) = (format!("B{}", CHOICE + 1), trial.cell());
        w.write_with_format(LIVE, 1, live(format!("IF({trial_cell}>0,{trial_cell},{choice})"), (self.live + 1) as f64), &count(plain()))?;
        w.write_with_format(LIVE, 2, "The case above, except while Excel tries each one for the comparison", &quiet().set_indent(1))?;
        w.write_with_format(NAME, 0, "Its name", &plain().set_indent(1))?;
        let pick = format!("$B${}", LIVE + 1);
        let name = Formula::new(format!("INDEX(C{0}:{last}{0},{pick})", COMPARED + 1)).set_result(cases[self.live].name.clone());
        w.write_with_format(NAME, 1, name, &strong().set_align(FormatAlign::Right))?;

        // What each case gives. Excel fills the table by trying one case after another.
        let under = |f: Format| f.set_align(FormatAlign::Right).set_border_bottom(FormatBorder::Thin);
        w.write_with_format(COMPARED, 0, "The cases compared", &heading)?;
        w.write_with_format(COMPARED, 1, "On show", &strong().set_align(FormatAlign::Right))?;
        w.write_with_format(COMPARED + 1, 0, "Number", &quiet().set_indent(1))?;
        for (i, case) in (0u16..).zip(cases) {
            w.write_with_format(COMPARED, 2 + i, case.name.as_str(), &strong().set_align(FormatAlign::Right))?;
            w.write_with_format(COMPARED + 1, 2 + i, f64::from(i + 1), &under(quiet()).set_num_format("0_)"))?;
        }
        let compared = m.compared();
        for (row, &c) in (COMPARED + 2..).zip(&compared) {
            let cell = m.model.cell(c);
            let style = if c == m.keys.value { Style::Total } else { Style::Line };
            w.write_with_format(row, 0, named(m, c), &if style == Style::Total { strong() } else { plain().set_indent(1) })?;
            self.link(w, Spot { sheet, row, col: 1 }, c, style, false)?;
            let f = plain().set_num_format(self.number(cell.unit));
            let f = if style == Style::Total { f.set_bold() } else { f };
            for (i, case) in (0u16..).zip(cases) {
                self.table_cell(w, row, 2 + i, held(cell.unit, m.model.get(&case.state, c)), &f)?;
            }
        }
        let (top, end) = (COMPARED + 2, COMPARED + 1 + compared.len() as u32);
        let first = format!("C{}", top + 1);
        self.tables.push(DataTable {
            sheet,
            rest: (top..=end).flat_map(|r| (2..2 + n).map(move |c| format!("{}{}", letters(c), r + 1))).skip(1).collect(),
            formula: format!("<f t=\"dataTable\" ref=\"{first}:{last}{}\" dt2D=\"0\" dtr=\"1\" r1=\"{trial_cell}\"/>", end + 1),
            first,
        });

        // What each case assumes.
        let title = |w: &mut Worksheet, row: u32, words: &str| -> Result<(), ExportError> {
            w.write_with_format(row, 0, words, &heading)?;
            Ok(())
        };
        let same = |w: &mut Worksheet, row: u32, col: u16, i: u16, f: &Format| -> Result<(), ExportError> {
            let text = format!("{}${}", letters(2 + i), COMPARED + 1);
            w.write_with_format(row, col, Formula::new(text).set_result(cases[i as usize].name.clone()), f)?;
            Ok(())
        };
        let row = self.layout.assumed;
        title(w, row, "What each case assumes")?;
        w.write_with_format(row, 1, "On show", &under(strong()))?;
        for i in 0..n {
            same(w, row, 2 + i, i, &under(strong()))?;
        }
        for (row, c) in self.layout.single.clone() {
            let cell = m.model.cell(c);
            w.write_with_format(row, 0, named(m, c), &plain().set_indent(1))?;
            let f = self.look(Look { unit: cell.unit, ink: Ink::Formula, style: Style::Line, forecast: false, odd: false, dollar: false });
            w.write_with_format(row, 1, live(format!("INDEX(C{0}:{last}{0},{pick})", row + 1), held(cell.unit, self.get(c))), &f)?;
            for i in 0..n {
                self.case_cell(w, row, 2 + i, c, i as usize)?;
            }
            match self.case_words(&[(0, c)]) {
                Some(words) => w.write_with_format(row, 2 + n, words, &quiet().set_font_color(color(AMBER)).set_indent(1))?,
                None => w.write_with_format(row, 2 + n, cell.note.as_str(), &quiet().set_indent(1))?,
            };
        }
        for (top, cells) in self.layout.yearly.clone() {
            let cell = m.model.cell(cells[0].1);
            let years: Vec<_> = cells.iter().map(|&(col, _)| (col, self.places.ruler[col as usize - 1].clone(), true)).collect();
            self.head(w, top, &cell.label, &years, false)?;
            w.write_with_format(top + 1, 0, "On show", &strong())?;
            for i in 0..n {
                same(w, top + 2 + u32::from(i), 0, i, &plain().set_indent(1))?;
            }
            let f = self.look(Look { unit: cell.unit, ink: Ink::Formula, style: Style::Total, forecast: true, odd: false, dollar: false });
            for &(col, c) in &cells {
                let l = letters(col);
                let text = format!("INDEX({l}{}:{l}{},{pick})", top + 3, top + 2 + u32::from(n));
                w.write_with_format(top + 1, col, live(text, held(cell.unit, self.get(c))), &f)?;
                for i in 0..n {
                    self.case_cell(w, top + 2 + u32::from(i), col, c, i as usize)?;
                }
            }
            let beside = (self.places.ruler.len() as u16 + 1).max(BESIDE);
            match self.case_words(&cells) {
                Some(words) => w.write_with_format(top + 1, beside, words, &quiet().set_font_color(color(AMBER)).set_indent(1))?,
                None => w.write_with_format(top + 1, beside, cell.note.as_str(), &quiet().set_indent(1))?,
            };
        }

        let row = self.layout.based;
        title(w, row, "Where the cases come from")?;
        for (i, case) in (0u16..).zip(cases) {
            same(w, row + 1 + u32::from(i), 0, i, &plain().set_indent(1))?;
            let at = row + 1 + u32::from(i);
            w.merge_range(at, 1, at, BESIDE - 1, &case.about, &quiet().set_text_wrap().set_align(FormatAlign::Top))?;
            let lines = (case.about.chars().count() / 150 + 1) as f64;
            if lines > 1.0 {
                w.set_row_height(at, 13.5 * lines)?;
                self.papers[sheet].heights.insert(at, 13.5 * lines);
            }
        }
        let p = &mut self.papers[sheet];
        p.holds(trial.row, BESIDE - 1);
        for at in [COMPARED, self.layout.assumed, row].into_iter().chain(self.layout.yearly.iter().map(|y| y.0)) {
            p.table(at);
        }
        self.zero(w, trial, "Tried by Excel while it fills the comparison. Leave at zero")?;
        w.set_freeze_panes(HEAD, 1)?;
        w.set_tab_color(color(AMBER));
        Ok(())
    }

    /// Which cases were changed by hand, for one line.
    fn case_words(&self, cells: &[(u16, CellId)]) -> Option<String> {
        let mut words = vec![];
        for (i, case) in self.cases.iter().enumerate() {
            for &(_, c) in cells {
                let Some(was) = self.case_was(i, c) else { continue };
                let cell = self.m.model.cell(c);
                let year = cell.period.as_ref().filter(|_| cells.len() > 1).map_or(String::new(), |p| format!(" {p}"));
                words.push(format!("{}{year} was {}", case.name, said(cell.unit, was)));
            }
        }
        let more = words.len().saturating_sub(3);
        words.truncate(3);
        if more > 0 {
            words.push(format!("and {more} more"));
        }
        (!words.is_empty()).then(|| format!("changed by hand: {}", words.join(", ")))
    }
}

/// A figure's name with its year or company.
fn named(m: &CompanyModel, c: CellId) -> String {
    let c = m.model.cell(c);
    c.period.as_ref().map_or(c.label.clone(), |p| format!("{}, {p}", c.label))
}
