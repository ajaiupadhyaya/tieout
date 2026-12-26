//! How each tab comes out of a printer: what is printed, how large, and where a page ends.
//!
//! Excel ignores page breaks on a sheet that it is told to fit to a width, so the scale is worked
//! out here instead. A table goes on one page if a page can hold it, and a part of one always.

use std::collections::HashMap;

use rust_xlsxwriter::Worksheet;

use super::place::HEAD;
use super::{Export, ExportError};

/// US Letter on its side, less the margins, in inches.
const WIDE: f64 = 11.0 - 2.0 * SIDE;
const TALL: f64 = 8.5 - TOP - BOTTOM;
const SIDE: f64 = 0.4;
const TOP: f64 = 0.45;
const BOTTOM: f64 = 0.65;
/// Programs and printers differ a little in how high they set a row, and more in how wide a column.
const SPARE: f64 = 0.96;
const SPARE_WIDE: f64 = 0.91;
/// Smaller than this, in percent, and ten-point figures are hard to read.
const LEAST: f64 = 54.0;
/// A tab with more rows than this is printed no larger than this, to save paper.
const LONG: u32 = 200;
const SMALL: f64 = 65.0;
/// Of a row and a column that nobody has set.
pub const ROW: f64 = 15.0;
pub const FIRST_WIDTH: f64 = 46.0;
pub const WIDTH: f64 = 12.5;
/// Beyond everything that is printed on a tab with more than years on it: where the basis of a line by year stands.
pub const BESIDE: u16 = 13;

/// What there is to print on a tab.
pub struct Paper {
    /// The last column and the first row that are not printed any more.
    pub right: u16,
    pub end: u32,
    /// Rows a page may start with, and whether a whole table starts there or only a part of one.
    pub starts: Vec<(u32, bool)>,
    /// Rows at the top of every page.
    pub repeat: u32,
    /// Rows that are not as high as the others, in points.
    pub heights: HashMap<u32, f64>,
    /// Breaks that have to be there, whatever would fit.
    pub forced: Vec<u32>,
}

impl Default for Paper {
    fn default() -> Self {
        Paper { right: 1, end: HEAD, starts: vec![], repeat: HEAD, heights: HashMap::new(), forced: vec![] }
    }
}

/// A column holds about this many letters, and what does not fit runs on into the next.
fn letters_in(columns: f64) -> f64 {
    columns * WIDTH * 1.12
}

impl Paper {
    /// Makes room for a cell.
    pub fn holds(&mut self, row: u32, col: u16) {
        self.right = self.right.max(col + 1);
        self.end = self.end.max(row + 1);
    }

    /// Makes room for words that run on over empty cells.
    pub fn says(&mut self, row: u32, col: u16, words: &str) {
        let n = words.chars().count() as f64;
        self.holds(row, col + (n / letters_in(1.0)) as u16);
    }

    pub fn part(&mut self, row: u32) {
        self.starts.push((row, false));
    }

    pub fn table(&mut self, row: u32) {
        self.starts.push((row, true));
    }

    fn height(&self, rows: std::ops::Range<u32>) -> f64 {
        rows.map(|r| self.heights.get(&r).copied().unwrap_or(ROW)).sum()
    }

    /// The scale in percent, and the rows that start a new page.
    fn pages(&self) -> (u16, Vec<u32>) {
        let points = |chars: f64| (chars * 7.0 + 5.0).floor() * 0.75;
        let width = points(FIRST_WIDTH) + f64::from(self.right - 1) * points(WIDTH);
        let mut starts = self.starts.clone();
        starts.push((0, true));
        // Where two start together, the table counts.
        starts.sort_by_key(|x| (x.0, !x.1));
        starts.dedup_by_key(|x| x.0);
        starts.retain(|x| x.0 < self.end);
        // The rows of each part, by table.
        let mut tables: Vec<Vec<(u32, u32)>> = vec![];
        for (i, &(from, whole)) in starts.iter().enumerate() {
            let part = (from, starts.get(i + 1).map_or(self.end, |n| n.0));
            match tables.last_mut().filter(|_| !whole) {
                Some(t) => t.push(part),
                None => tables.push(vec![part]),
            }
        }
        let repeated = self.height(0..self.repeat);
        let room = |scale: f64| TALL * 72.0 * SPARE / (scale / 100.0) - repeated;
        let rows = |t: &[(u32, u32)]| self.height(t[0].0.max(self.repeat)..t[t.len() - 1].1);
        let mut scale = (WIDE * 72.0 * SPARE_WIDE / width * 100.0).min(if self.end > LONG { SMALL } else { 100.0 });
        // A little smaller, if that keeps a table together.
        for t in &tables {
            let needs = TALL * 72.0 * SPARE / (rows(t) + repeated) * 100.0;
            if needs < scale && needs >= LEAST {
                scale = needs;
            }
        }
        let scale = scale.floor();
        let room = room(scale);
        let (mut breaks, mut used) = (vec![], 0.0);
        let mut add = |from: u32, high: f64| {
            if used > 0.0 && (used + high > room || self.forced.contains(&from)) {
                breaks.push(from);
                used = 0.0;
            }
            used += high;
            // What is longer than a page runs on, and Excel breaks it where the page is full.
            if used > room {
                used %= room;
            }
        };
        for t in &tables {
            let high = rows(t);
            if high <= room {
                add(t[0].0, high);
            } else {
                for part in t {
                    add(part.0, rows(std::slice::from_ref(part)));
                }
            }
        }
        (scale as u16, breaks)
    }
}

impl Export<'_> {
    pub(super) fn print(&self, w: &mut Worksheet, sheet: usize) -> Result<(), ExportError> {
        let p = &self.papers[sheet];
        let (scale, breaks) = p.pages();
        w.set_print_scale(scale);
        w.set_print_area(0, 0, p.end - 1, p.right - 1)?;
        if !breaks.is_empty() {
            w.set_page_breaks(&breaks)?;
        }
        Ok(())
    }

    /// What all tabs have in common on paper: the size, the margins, the foot and the rows at the top.
    pub(super) fn paper(&self, w: &mut Worksheet, repeat: u32) -> Result<(), ExportError> {
        w.set_landscape().set_paper_size(1).set_margins(SIDE, SIDE, TOP, BOTTOM, 0.3, 0.3);
        w.set_footer("&L&9&F, &A&C&9From SEC filings, by Tieout&R&9&D, page &P of &N");
        w.set_repeat_rows(0, repeat - 1)?;
        Ok(())
    }
}
