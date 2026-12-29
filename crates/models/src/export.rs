//! The model as a workbook a person can read, change and check: a tab for each screen,
//! every figure in one place, and every formula live.

mod cases;
mod formula;
mod place;
mod review;
mod tables;

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read, Write};

use rust_xlsxwriter::{
    Chart, ChartFont, ChartFormat, ChartLegendPosition, ChartLine, ChartType, Color, ConditionalFormatFormula, DataValidation, DataValidationRule, DocProperties, ExcelDateTime, Format, FormatAlign, FormatBorder, Formula, Url,
    Workbook, Worksheet, XlsxError,
};
use tieout_engine::{CellId, Expr, Kind, State, Unit};

use crate::cases::Case;
use crate::company::CompanyModel;
use crate::layout::{SheetId, Style};
use formula::{Refs, Spot, Writer, letters, reads, shape};
use place::{CASES, FIRST, HEAD, INTEREST, PASSES, Places, Table, WORKINGS, place};

#[derive(Debug)]
pub struct ExportError(pub String);
impl std::fmt::Display for ExportError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "the workbook could not be written: {}", self.0)
    }
}
impl std::error::Error for ExportError {}
impl From<XlsxError> for ExportError {
    fn from(e: XlsxError) -> Self {
        ExportError(e.to_string())
    }
}
impl From<std::io::Error> for ExportError {
    fn from(e: std::io::Error) -> Self {
        ExportError(e.to_string())
    }
}
impl From<zip::result::ZipError> for ExportError {
    fn from(e: zip::result::ZipError) -> Self {
        ExportError(e.to_string())
    }
}

const INK: u32 = 0x1B1A18;
const AMBER: u32 = 0xC2560C;
const BLUE: u32 = 0x0000FF;
const GREEN: u32 = 0x00752F;
const GREY: u32 = 0x857F74;
const RULE: u32 = 0xB9B3A7;
/// Behind an assumption.
const PALE: u32 = 0xFFF5D6;
/// Behind a forecast.
const BAND: u32 = 0xF5F3EE;
const LIGHT: u32 = 0xD9A37A;
const RED: u32 = 0xC00000;
/// Beside an assumption that is not typed where it is used.
const BY_CASE: &str = "by case: change it on the Cases tab";
const PASS: &str = "all pass";
const FAIL: &str = "look at the Summary";
/// Column of the range tab where the figures behind its chart begin.
const DRAWN: u16 = 11;

/// Money and shares are held in millions, as they are shown.
const MILLION: f64 = 1e6;
/// In millions. Assets may differ from claims by what the filed statements were rounded to.
const ROUNDING: f64 = 5.0;
/// In millions: a dollar. What is exact in theory is out by less than this in a computer.
const NOTHING: f64 = 1e-6;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Ink {
    /// A number typed in or filed.
    Typed,
    Assumption,
    Formula,
    /// Taken from another tab as it is.
    Link,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Look {
    unit: Unit,
    ink: Ink,
    style: Style,
    forecast: bool,
    /// Its formula is not that of its neighbours.
    odd: bool,
}

/// The formula of one cell as text.
#[derive(Clone)]
struct Text {
    text: String,
    /// Taken from another tab as it is.
    link: bool,
    odd: bool,
}

/// A formula and where it goes.
struct Line<'e> {
    at: Spot,
    expr: Cow<'e, Expr>,
    /// Only another cell, shown again.
    link: bool,
}

/// A test of the model by itself.
struct Check {
    label: &'static str,
    /// With `ROOM` where the most it may be out goes.
    text: String,
    /// `None` when there is nothing to compare.
    ok: Option<bool>,
    /// In millions.
    room: Option<f64>,
}

/// A table Excel fills by running the model again. It has no formula text of its own.
struct DataTable {
    sheet: usize,
    first: String,
    /// Its other cells.
    rest: Vec<String>,
    formula: String,
}

struct Export<'a> {
    m: &'a CompanyModel,
    /// The case on show.
    s: &'a State,
    cases: &'a [Case],
    live: usize,
    /// The cases as the app opens with them, and as they would be around the base case as it is now.
    opened: [Vec<Case>; 2],
    layout: cases::Layout,
    places: Places,
    names: Vec<&'static str>,
    looks: HashMap<Look, Format>,
    /// Whether money needs a decimal to be worth reading in millions.
    small: bool,
    tables: Vec<DataTable>,
    grids: Vec<tables::Placed>,
    /// What the tables vary: cells beside each lever, added wherever a formula uses the lever.
    steps: HashMap<CellId, Vec<Spot>>,
    /// The cell that sums up the checks, once the summary has placed it, and whether they all pass.
    verdict: (Spot, bool),
}

fn color(c: u32) -> Color {
    Color::RGB(c)
}

fn plain() -> Format {
    Format::new().set_font_name("Arial").set_font_size(10).set_font_color(color(INK))
}

/// A figure in words.
fn said(unit: Unit, x: f64) -> String {
    let big = |x: f64| if x.abs() >= 1e9 { format!("{:.2}bn", x / 1e9) } else { format!("{:.1}m", x / 1e6) };
    let sign = if x < 0.0 { "-" } else { "" };
    match unit {
        _ if !x.is_finite() => "missing".into(),
        Unit::Money => format!("{sign}${}", big(x.abs())),
        Unit::Shares => big(x),
        Unit::PerShare => format!("{sign}${:.2}", x.abs()),
        Unit::Percent => format!("{:.1}%", x * 100.0),
        Unit::Multiple => format!("{x:.1}x"),
        Unit::Days => format!("{x:.1}"),
        Unit::Number => format!("{x:.2}"),
        Unit::Switch => format!("{x:.0}"),
        Unit::Date => crate::timing::from_serial(x).map_or("missing".into(), |d| d.format("%-d %b %Y").to_string()),
    }
}

fn quiet() -> Format {
    plain().set_font_color(color(GREY))
}

fn strong() -> Format {
    plain().set_bold()
}

fn typeface(size: u8) -> ChartFont {
    let mut f = ChartFont::new();
    f.set_name("Arial").set_size(size).set_color(color(INK));
    f
}

/// The typeface of the sheet, and no frame.
fn dress(chart: &mut Chart) {
    chart.title().set_font(typeface(11).set_bold());
    chart.legend().set_font(&typeface(9));
    chart.x_axis().set_font(&typeface(9)).set_format(ChartFormat::new().set_no_line());
    chart.y_axis().set_font(&typeface(9)).set_format(ChartFormat::new().set_no_line());
    chart.chart_area().set_format(ChartFormat::new().set_no_border());
}

/// A figure as the workbook holds it.
fn held(unit: Unit, x: f64) -> f64 {
    if matches!(unit, Unit::Money | Unit::Shares) { x / MILLION } else { x }
}

/// A formula with the answer the engine has, so that the file reads right before it is recalculated.
fn live(text: String, v: f64) -> Formula {
    Formula::new(text).set_result(if v.is_finite() { format!("{v:?}") } else { "#N/A".into() })
}

impl Export<'_> {
    fn get(&self, c: CellId) -> f64 {
        self.m.model.get(self.s, c)
    }

    fn find(&self, key: &str) -> Option<CellId> {
        self.m.model.find(key)
    }

    fn number(&self, unit: Unit) -> &'static str {
        match unit {
            Unit::Money if self.small => "#,##0.0_);(#,##0.0);\"–\"_)",
            Unit::Money => "#,##0_);(#,##0);\"–\"_)",
            Unit::Shares => "#,##0.0_);(#,##0.0);\"–\"_)",
            Unit::Percent => "0.0%_);(0.0%);\"–\"_)",
            Unit::Multiple => "0.0\"x\"_);(0.0\"x\");\"–\"_)",
            Unit::PerShare => "$#,##0.00_);($#,##0.00);\"–\"_)",
            Unit::Days => "0.0_);(0.0);\"–\"_)",
            Unit::Number => "0.00_);(0.00);\"–\"_)",
            Unit::Switch => "0_)",
            Unit::Date => "d mmm yyyy",
        }
    }

    fn look(&mut self, l: Look) -> Format {
        if let Some(f) = self.looks.get(&l) {
            return f.clone();
        }
        let mut f = plain().set_num_format(self.number(l.unit)).set_font_color(color(match l.ink {
            Ink::Typed | Ink::Assumption => BLUE,
            Ink::Formula => INK,
            Ink::Link => GREEN,
        }));
        if l.ink == Ink::Assumption {
            f = f.set_background_color(color(PALE));
        } else if l.forecast {
            f = f.set_background_color(color(BAND));
        }
        match l.style {
            Style::Total => f = f.set_bold().set_border_top(FormatBorder::Thin).set_border_color(color(RULE)),
            Style::Ratio => f = f.set_italic(),
            _ => {}
        }
        if l.odd {
            f = f.set_border_left(FormatBorder::Dotted).set_border_left_color(color(AMBER));
        }
        self.looks.insert(l, f.clone());
        f
    }

    /// The formulas of neighbouring cells, each written so that it can be copied to the next: what
    /// they all read has dollars, and what moves along with them has none. Beside each is the same
    /// formula by distance, which is equal for two cells that hold one formula.
    fn copies(&self, lines: &[Line], at: &dyn Fn(Spot, CellId) -> Spot, down: bool, table: bool) -> Vec<(String, String)> {
        let step = |s: Spot| if down { Spot { row: s.row + 1, ..s } } else { Spot { col: s.col + 1, ..s } };
        let known: Vec<(String, Vec<CellId>, Vec<Spot>)> = lines
            .iter()
            .map(|l| {
                let ids = reads(&l.expr);
                let spots = ids.iter().map(|&c| at(l.at, c)).collect();
                (shape(&l.expr), ids, spots)
            })
            .collect();
        let mut out = vec![];
        let mut from = 0;
        while from < lines.len() {
            // A figure on its own is the same for every year, even where no neighbour shows it.
            let mut fixed: Vec<bool> = known[from].1.iter().map(|c| table && self.places.single.contains(c)).collect();
            let mut to = from + 1;
            while to < lines.len() && lines[to].at == step(lines[to - 1].at) && known[to].0 == known[from].0 {
                // Each cell read has to stay or to move along, and to go on doing so.
                let pairs = known[to - 1].2.iter().zip(&known[to].2);
                let Some(stays) = pairs.map(|(a, b)| if a == b { Some(true) } else { (step(*a) == *b).then_some(false) }).collect::<Option<Vec<bool>>>() else { break };
                if to > from + 1 && stays != fixed {
                    break;
                }
                fixed = stays;
                to += 1;
            }
            for l in &lines[from..to] {
                let write = |refs: Refs| {
                    let none = |_: CellId| vec![];
                    let steps = |c: CellId| self.steps.get(&c).cloned().unwrap_or_default();
                    let place = |c: CellId| at(l.at, c);
                    Writer { at: &place, names: &self.names, here: l.at.sheet, plus: if l.link { &none } else { &steps }, refs, seen: Default::default() }.text(&l.expr)
                };
                out.push((write(Refs::Held(&fixed)), write(Refs::From(l.at, &fixed))));
            }
            from = to;
        }
        out
    }

    /// Where a row of years turns from formulas to typed numbers, or back. An assumption shows
    /// that by its colour, and what a company files changes with the years.
    fn breaks(&self, rows: &[place::Row], sheet: usize, texts: &HashMap<(u32, u16), Text>) -> HashSet<(u32, u16)> {
        let mut out = HashSet::new();
        if self.page_of(SheetId::Filings).map(|i| i + FIRST) == Some(sheet) {
            return out;
        }
        for r in rows.iter().filter(|r| r.table == Table::Years) {
            // A formula, or a typed number that is not an assumption, or neither.
            let sort = |col: u16, c: CellId| match texts.contains_key(&(r.row, col)) {
                true => Some(true),
                false => (self.m.model.cell(c).kind != Kind::Input).then_some(false),
            };
            for &(col, c) in &r.cells {
                let left = r.cells.iter().find(|x| x.0 + 1 == col);
                if let Some((a, b)) = left.and_then(|&(l, x)| sort(l, x)).zip(sort(col, c)) {
                    if a != b {
                        out.insert((r.row, col));
                    }
                }
            }
        }
        out
    }

    /// Every formula of a page. A cell that breaks the run of its row, or stands apart from all
    /// its neighbours in a table of companies, is marked.
    fn texts(&self, rows: &[place::Row], sheet: usize) -> HashMap<(u32, u16), Text> {
        let timed: HashSet<u32> = rows.iter().filter(|r| r.table == Table::Years).map(|r| r.row).collect();
        // The cell that closes a loop is read from the last pass.
        let at = |here: Spot, c: CellId| match self.places.members.get(&c) {
            Some(m) if m.closes && self.places.home[&c] == here => Spot { sheet: self.interest(), row: self.places.groups[m.group].line(PASSES - 1, m.line), col: m.col },
            // What differs by case is read from the case in use.
            _ if self.places.home[&c] == here && self.layout.live.contains_key(&c) => self.layout.live[&c],
            _ => self.nearest(here, c, timed.contains(&here.row)),
        };
        let line = |row: &place::Row, col: u16, c: CellId| {
            let here = Spot { sheet, row: row.row, col };
            let cell = self.m.model.cell(c);
            let expr = if self.places.home[&c] != here || cell.loop_start().is_some() || self.layout.live.contains_key(&c) {
                Cow::Owned(Expr::Cell(c))
            } else if cell.kind == Kind::Formula {
                Cow::Borrowed(&cell.expr)
            } else {
                return None;
            };
            Some(Line { at: here, link: matches!(expr, Cow::Owned(_)), expr })
        };
        let mut out = HashMap::new();
        let mut by_distance: HashMap<(u32, u16), String> = HashMap::new();
        let mut keep = |lines: &[Line], done: Vec<(String, String)>| {
            for (l, (text, apart)) in lines.iter().zip(done) {
                let link = match &*l.expr {
                    Expr::Cell(x) => at(l.at, *x).sheet != sheet && (l.link || !self.steps.contains_key(x)),
                    _ => false,
                };
                out.insert((l.at.row, l.at.col), Text { text, link, odd: false });
                by_distance.insert((l.at.row, l.at.col), apart);
            }
        };
        for r in rows.iter().filter(|r| r.table != Table::Down) {
            let lines: Vec<Line> = r.cells.iter().filter_map(|&(col, c)| line(r, col, c)).collect();
            keep(&lines, self.copies(&lines, &at, false, r.table == Table::Years));
        }
        // Companies stand one under another, and the statistics below them side by side.
        let mut alone: Vec<Line> = vec![];
        let mut columns: Vec<Line> = rows.iter().filter(|r| r.table == Table::Down).flat_map(|r| r.cells.iter().filter_map(|&(col, c)| line(r, col, c)).collect::<Vec<_>>()).collect();
        columns.sort_by_key(|l| (l.at.col, l.at.row));
        let mut runs: Vec<Vec<Line>> = vec![];
        for l in columns {
            match runs.last_mut().filter(|r| { let p = r.last().expect("a run has a line"); p.at.col == l.at.col && p.at.row + 1 == l.at.row && shape(&p.expr) == shape(&l.expr) }) {
                Some(r) => r.push(l),
                None => runs.push(vec![l]),
            }
        }
        for r in runs {
            if r.len() > 1 { keep(&r, self.copies(&r, &at, true, true)) } else { alone.extend(r) }
        }
        alone.sort_by_key(|l| (l.at.row, l.at.col));
        keep(&alone, self.copies(&alone, &at, false, false));

        for r in rows.iter().filter(|r| r.table != Table::Single) {
            for &(col, _) in &r.cells {
                let here = (r.row, col);
                let Some(own) = by_distance.get(&here) else { continue };
                let differs = |x: Option<&String>| x.map(|x| x != own);
                let odd = if r.table == Table::Years {
                    differs(by_distance.get(&(r.row, col - 1))) == Some(true)
                } else {
                    let near: Vec<bool> = [(r.row - 1, col), (r.row + 1, col), (r.row, col - 1), (r.row, col + 1)].iter().filter_map(|k| differs(by_distance.get(k))).collect();
                    !out[&here].link && !near.is_empty() && near.iter().all(|x| *x)
                };
                out.get_mut(&here).expect("it has a text").odd = odd;
            }
        }
        out
    }

    /// Where a formula reads a cell from. A line by year reads last year's figure from the column
    /// beside it, on its own tab or on the forecast, even if the figure was filed: that way the
    /// first year of the forecast has the formula of all the others.
    fn nearest(&self, here: Spot, c: CellId, timed: bool) -> Spot {
        let home = self.places.home[&c];
        if !timed || home.sheet == here.sheet {
            return home;
        }
        let forecast = self.page_of(SheetId::Forecast).map(|i| i + FIRST);
        let on = |sheet: usize| self.places.shown.get(&(sheet, c)).copied().filter(|&s| s != here);
        match on(here.sheet) {
            Some(s) if s.col != here.col || s.sheet != home.sheet => s,
            _ if self.page_of(SheetId::Filings).map(|i| i + FIRST) == Some(home.sheet) => forecast.and_then(on).unwrap_or(home),
            _ => home,
        }
    }

    fn interest(&self) -> usize {
        self.names.iter().position(|n| *n == INTEREST).expect("a model with a loop has a tab for it")
    }

    fn cell(&self, here: usize, c: CellId) -> String {
        self.list(here, &[c])
    }

    /// Cells for a list in a formula, as one range if they are neighbours.
    fn list(&self, here: usize, cells: &[CellId]) -> String {
        let w = Writer { at: &|c| self.places.home[&c], names: &self.names, here, plus: &|_| vec![], refs: Refs::Plain, seen: Default::default() };
        (cells.len() > 1).then(|| w.range(cells)).flatten().unwrap_or_else(|| cells.iter().map(|&c| w.cell(c)).collect::<Vec<_>>().join(","))
    }

    /// Writes a cell where it lives, or a link to it anywhere else.
    fn put(&mut self, w: &mut Worksheet, here: Spot, id: CellId, style: Style, forecast: bool, text: Option<&Text>, breaks: bool) -> Result<(), ExportError> {
        let c = self.m.model.cell(id);
        let v = held(c.unit, self.get(id));
        let ink = match (text, c.kind) {
            (Some(t), _) if t.link => Ink::Link,
            (Some(_), _) => Ink::Formula,
            (None, Kind::Input) => Ink::Assumption,
            (None, _) => Ink::Typed,
        };
        let mut f = self.look(Look { unit: c.unit, ink, style, forecast, odd: breaks || text.is_some_and(|t| t.odd) });
        if c.unit == Unit::Number && v >= 1.0 && v.fract() == 0.0 && ink != Ink::Assumption {
            f = f.set_num_format("0_)"); // a count
        }
        if ink == Ink::Assumption {
            self.only_numbers(w, here.row, here.col, id)?;
        }
        match text {
            Some(t) if t.text.len() > 8000 => return Err(ExportError(format!("the formula for {} is too long for Excel", c.key))),
            Some(t) => w.write_with_format(here.row, here.col, live(t.text.clone(), v), &f)?,
            // A blank would count as zero in Excel. A missing figure must not.
            None if v.is_nan() => w.write_with_format(here.row, here.col, live("NA()".into(), v), &f)?,
            None => w.write_with_format(here.row, here.col, v, &f)?,
        };
        Ok(())
    }

    /// Text in place of a number would spread an error through the whole model.
    fn only_numbers(&self, w: &mut Worksheet, row: u32, col: u16, id: CellId) -> Result<(), ExportError> {
        let cell = self.m.model.cell(id);
        let unit = cell.unit;
        let (a, b) = crate::bounds(&cell.key, unit);
        let rule = if unit == Unit::Switch {
            let one_or_zero = DataValidation::new().allow_list_strings(&["1", "0"])?;
            one_or_zero.set_error_title("Choose 1 or 0")?.set_error_message("1 charges interest on average balances, 0 on opening ones.")?
        } else {
            DataValidation::new()
                .allow_decimal_number(DataValidationRule::Between(held(unit, a), held(unit, b)))
                .set_error_title("A number is needed")?
                .set_error_message("Type a number, such as 5% or 0.05. Money and shares are in millions.")?
        };
        w.add_data_validation(row, col, row, col, &rule.ignore_blank(false))?;
        Ok(())
    }

    /// Writes a link to a cell of another tab.
    fn link(&mut self, w: &mut Worksheet, here: Spot, id: CellId, style: Style, forecast: bool) -> Result<(), ExportError> {
        let text = Text { text: self.cell(here.sheet, id), link: true, odd: false };
        self.put(w, here, id, style, forecast, Some(&text), false)
    }

    /// The one line every tab has in its frozen heading: the case on show, and whether the model agrees with itself.
    fn status(&self, w: &mut Worksheet, sheet: usize) -> Result<(), ExportError> {
        let (spot, pass) = self.verdict;
        let cell = if sheet == 0 { spot.cell() } else { format!("{}!{}", self.names[0], spot.cell()) };
        let words = format!("{} case. Checks: {}", self.cases[self.live].name, if pass { PASS } else { FAIL });
        let text = format!("{}&\" case. Checks: \"&{cell}", self.case_name(sheet));
        w.write_with_format(HEAD - 1, 0, Formula::new(text).set_result(words), &quiet().set_font_color(color(GREEN)))?;
        let wrong = ConditionalFormatFormula::new().set_rule(format!("{cell}<>\"{PASS}\"").as_str()).set_format(Format::new().set_bold().set_font_color(color(RED)));
        w.add_conditional_format(HEAD - 1, 0, HEAD - 1, 0, &wrong)?;
        Ok(())
    }

    fn title(&self, w: &mut Worksheet, name: &str, about: &str) -> Result<(), ExportError> {
        w.set_screen_gridlines(false);
        w.write_with_format(0, 0, name, &plain().set_bold().set_font_size(16))?;
        w.write_with_format(1, 0, about, &quiet())?;
        w.set_landscape();
        w.set_print_fit_to_pages(1, 0);
        w.set_footer(format!("&L&9{} from SEC filings, by Tieout&C&9&A&R&9&P of &N", self.m.ticker.replace('&', "&&")));
        Ok(())
    }

    fn page(&mut self, w: &mut Worksheet, i: usize) -> Result<(), ExportError> {
        let p = std::mem::take(&mut self.places.pages[i].rows);
        let sheet = i + FIRST;
        let about = match self.places.pages[i].id {
            Some(SheetId::Filings) => "As filed with the SEC, US$ millions. The Sources tab links each figure to its filing",
            Some(SheetId::Forecast) => "US$ millions. Shaded years are forecasts; change the blue assumptions",
            Some(SheetId::Capital) => "What lenders and owners need to earn. US$ and shares in millions",
            Some(SheetId::Value) => "What the shares are worth. US$ and shares in millions, except per share",
            Some(SheetId::Peers) => "What the market pays for similar companies. US$ millions",
            Some(SheetId::Buyout) => "What a buyer using mostly debt could earn. US$ millions, except per share",
            Some(SheetId::Merger) => "Buying another company. US$ and shares in millions, except per share",
            Some(SheetId::Range) => "Every method side by side, US$ per share",
            Some(SheetId::Credit) => "How safe its debt is. US$ millions",
            Some(SheetId::Risk) => "How far the forecast could be out",
            Some(SheetId::Options) => "What being able to change course is worth. US$ millions",
            _ => "Steps the other tabs do not show. US$ and shares in millions, except per share",
        };
        let name = self.places.pages[i].name;
        self.title(w, &format!("{name}: {}", self.m.name), about)?;
        w.set_column_width(0, 46)?;
        w.set_column_range_width(1, 30, 12.5)?;

        self.status(w, sheet)?;
        for h in &self.places.pages[i].heads {
            self.head(w, h.row, &h.title, &h.names, h.wrap)?;
        }
        let mut texts = self.texts(&p, sheet);
        let breaks = self.breaks(&p, sheet, &texts);
        for (at, t) in &mut texts {
            t.odd |= breaks.contains(at);
        }
        for r in &p {
            let label = match r.style {
                Style::Heading => strong().set_font_color(color(AMBER)),
                Style::Total => strong(),
                Style::Ratio => plain().set_italic().set_indent(1),
                Style::Line => plain().set_indent(1),
            };
            w.write_with_format(r.row, 0, r.label.as_str(), &label)?;
            for &(col, c) in &r.cells {
                self.put(w, Spot { sheet, row: r.row, col }, c, r.style, col > r.actual, texts.get(&(r.row, col)), breaks.contains(&(r.row, col)))?;
            }
            if let Some(words) = self.edits(&r.cells) {
                let col = r.basis.map_or_else(|| r.cells.iter().map(|x| x.0).max().unwrap_or(0) + 1, |b| b.0);
                w.write_with_format(r.row, col, words, &quiet().set_font_color(color(AMBER)).set_indent(1))?;
            } else if let Some((col, _)) = r.basis.filter(|_| r.cells.iter().any(|x| self.layout.live.contains_key(&x.1) && self.places.home[&x.1] == Spot { sheet, row: r.row, col: x.0 })) {
                w.write_with_format(r.row, col, BY_CASE, &quiet().set_indent(1))?;
            } else if let Some((col, c)) = r.basis.filter(|(_, c)| !self.m.model.cell(*c).note.is_empty()) {
                w.write_with_format(r.row, col, self.m.model.cell(c).note.as_str(), &quiet().set_indent(1))?;
            }
        }
        // A missing figure is shown, but quietly. Excel may have its own word for the error.
        let p0 = &self.places.pages[i];
        w.add_conditional_format(HEAD, 1, p0.end + 40, 30, &ConditionalFormatFormula::new().set_rule(format!("ISERROR(B{})", HEAD + 1).as_str()).set_format(Format::new().set_font_color(color(RULE))))?;
        let only_table = p0.id.is_some() && p0.heads.len() == 1 && !p0.heads[0].names.is_empty();
        w.set_freeze_panes(if only_table { HEAD + 1 } else { HEAD }, 1)?;
        if only_table {
            w.set_repeat_rows(0, HEAD)?;
        }
        w.set_tab_color(color(match p0.id {
            Some(SheetId::Filings) => GREY,
            Some(SheetId::Forecast | SheetId::Capital | SheetId::Value) => AMBER,
            None => RULE,
            _ => INK,
        }));
        self.places.pages[i].rows = p;
        Ok(())
    }

    fn head(&self, w: &mut Worksheet, row: u32, title: &str, names: &[(u16, String, bool)], wrap: bool) -> Result<(), ExportError> {
        if !title.is_empty() {
            w.write_with_format(row, 0, title, &strong().set_font_color(color(AMBER)))?;
        }
        for (col, name, forecast) in names {
            let mut f = strong().set_align(FormatAlign::Right).set_border_bottom(FormatBorder::Thin).set_border_color(color(INK));
            if *forecast {
                f = f.set_background_color(color(BAND));
            }
            if wrap {
                f = f.set_text_wrap();
            }
            w.write_with_format(row, *col, name.as_str(), &f)?;
        }
        if wrap {
            w.set_row_height(row, 40)?;
        }
        Ok(())
    }

    /// Interest depends on cash and cash on interest. Here the circle is worked through a fixed
    /// number of times instead, which needs no setting in Excel and cannot trap an error.
    fn passes(&mut self, w: &mut Worksheet, sheet: usize) -> Result<(), ExportError> {
        self.title(w, &format!("{INTEREST}: {}", self.m.name), "Interest depends on cash, and cash on interest. Each pass starts from the interest of the one before, until it no longer moves. US$ millions")?;
        w.set_column_width(0, 46)?;
        w.set_column_range_width(1, 30, 12.5)?;
        self.status(w, sheet)?;
        let groups = std::mem::take(&mut self.places.groups);
        for (number, g) in groups.iter().enumerate() {
            let title = if g.lines.iter().any(|l| l.0.starts_with("Buyout")) { "The buyout, from the LBO tab" } else { "The company, from the Forecast tab" };
            let years: Vec<_> = g.loops.iter().map(|&(col, _)| (col, self.places.ruler[col as usize - 1].clone(), true)).collect();
            self.head(w, g.top, title, &years, false)?;
            let closing: Vec<usize> = (0..g.lines.len()).filter(|&i| g.lines[i].1).collect();
            // The cell of a line in a year, and that year's passes.
            let find = |line: usize, year: usize| g.loops[year].1.iter().position(|c| self.places.members[c].line == line).map(|i| (i, g.loops[year].1[i]));
            let done: Vec<Vec<Vec<f64>>> = g.loops.iter().map(|l| self.m.model.passes(self.s, &l.1, PASSES)).collect();
            let label = |line: usize| (0..g.loops.len()).find_map(|y| find(line, y)).map_or(String::new(), |c| self.m.model.cell(c.1).label.clone());
            // (row, label, style, cells as (column, unit, text, value))
            type Out = (u32, String, Style, Vec<(u16, Unit, Option<Text>, f64)>);
            let mut out: Vec<Out> = vec![];
            for &line in &closing {
                let cells = (0..g.loops.len()).filter_map(|y| find(line, y).map(|(_, c)| (g.loops[y].0, self.m.model.cell(c).unit, None, self.m.model.cell(c).loop_start().unwrap_or(0.0))));
                out.push((g.guess(line), format!("{}, first guess", label(line)), Style::Line, cells.collect()));
            }
            for k in 0..PASSES {
                // Within a pass a year reads its own loop from that pass, and all else from the model.
                let at = |here: Spot, c: CellId| match self.places.members.get(&c) {
                    Some(m) if m.group == number && m.col == here.col => {
                        let row = match (m.closes, k) {
                            (true, 0) => g.guess(m.line),
                            (true, _) => g.line(k - 1, m.line),
                            _ => g.line(k, m.line),
                        };
                        Spot { sheet, row, col: m.col }
                    }
                    _ => self.nearest(here, c, true),
                };
                for line in 0..g.lines.len() {
                    let row = g.line(k, line);
                    let found: Vec<(usize, usize, CellId)> = (0..g.loops.len()).filter_map(|y| find(line, y).map(|(i, c)| (y, i, c))).collect();
                    let lines: Vec<Line> = found.iter().map(|&(y, _, c)| Line { at: Spot { sheet, row, col: g.loops[y].0 }, expr: Cow::Borrowed(&self.m.model.cell(c).expr), link: false }).collect();
                    let texts = self.copies(&lines, &at, false, true);
                    let mut cells = vec![];
                    for (n, (&(y, i, c), (text, _))) in found.iter().zip(&texts).enumerate() {
                        let odd = n > 0 && g.loops[y].0 == lines[n - 1].at.col + 1 && texts[n - 1].1 != texts[n].1;
                        cells.push((g.loops[y].0, self.m.model.cell(c).unit, Some(Text { text: text.clone(), link: false, odd }), done[y][k][i]));
                    }
                    out.push((row, label(line), if g.lines[line].1 { Style::Total } else { Style::Line }, cells));
                }
            }
            for &line in &closing {
                let cells = (0..g.loops.len()).filter_map(|y| {
                    let (i, c) = find(line, y)?;
                    let name = letters(g.loops[y].0);
                    let text = format!("{name}{}-{name}{}", g.line(PASSES - 1, line) + 1, g.line(PASSES - 2, line) + 1);
                    Some((g.loops[y].0, self.m.model.cell(c).unit, Some(Text { text, link: false, odd: false }), done[y][PASSES - 1][i] - done[y][PASSES - 2][i]))
                });
                out.push((g.moved(line), format!("{}, moved in the last pass", label(line)), Style::Ratio, cells.collect()));
            }
            for k in 0..PASSES {
                w.write_with_format(g.pass(k), 0, format!("Pass {}", k + 1), &strong())?;
            }
            w.write_with_format(g.pass(PASSES), 0, "What is left to settle", &strong())?;
            for (row, label, style, cells) in out {
                let f = match style {
                    Style::Total => strong(),
                    Style::Ratio => plain().set_italic().set_indent(1),
                    _ => plain().set_indent(1),
                };
                w.write_with_format(row, 0, label, &f)?;
                for (col, unit, text, v) in cells {
                    let v = held(unit, v);
                    let ink = if text.is_some() { Ink::Formula } else { Ink::Typed };
                    let f = self.look(Look { unit, ink, style, forecast: true, odd: text.as_ref().is_some_and(|t| t.odd) });
                    match text {
                        Some(t) => w.write_with_format(row, col, live(t.text, v), &f)?,
                        None => w.write_with_format(row, col, v, &f)?,
                    };
                }
            }
            // The passes in between can be folded away with the button in the margin.
            w.group_rows(g.pass(1), g.pass(PASSES - 1) - 1)?;
        }
        self.places.groups = groups;
        w.set_freeze_panes(HEAD, 1)?;
        w.set_tab_color(color(RULE));
        Ok(())
    }

    fn page_of(&self, id: SheetId) -> Option<usize> {
        self.places.pages.iter().position(|p| p.id == Some(id))
    }

    /// What an assumption was before it was changed in the app. One that differs by case is marked with the cases.
    fn was(&self, c: CellId) -> Option<f64> {
        if self.layout.live.contains_key(&c) {
            return None;
        }
        let (now, was) = (self.get(c), self.m.model.get(&self.m.start, c));
        (self.m.model.cell(c).kind != Kind::Formula && now != was && !(now.is_nan() && was.is_nan())).then_some(was)
    }

    /// Says which figures of a row were changed in the app. Where they came from no longer holds.
    fn edits(&self, cells: &[(u16, CellId)]) -> Option<String> {
        let all: Vec<_> = cells.iter().filter_map(|&(_, c)| Some((self.m.model.cell(c), self.was(c)?))).collect();
        let (c, was) = all.first()?;
        if cells.len() == 1 {
            return Some(format!("changed in the app; it was {}", said(c.unit, *was)));
        }
        let mut words: Vec<_> = all.iter().take(3).map(|(c, was)| format!("{} was {}", c.period.as_deref().unwrap_or(&c.label), said(c.unit, *was))).collect();
        if all.len() > 3 {
            words.push(format!("and {} more", all.len() - 3));
        }
        Some(format!("changed in the app: {}", words.join(", ")))
    }

    fn table_cell(&self, w: &mut Worksheet, row: u32, col: u16, v: f64, f: &Format) -> Result<(), ExportError> {
        if v.is_finite() { w.write_with_format(row, col, v, f)? } else { w.write_with_format(row, col, live("NA()".into(), v), f)? };
        Ok(())
    }

    /// The ends that need the model run again, and the chart.
    fn range(&mut self, w: &mut Worksheet, i: usize) -> Result<(), ExportError> {
        let here = i + FIRST;
        let link = self.look(Look { unit: Unit::PerShare, ink: Ink::Link, style: Style::Line, forecast: false, odd: true });
        let helper = quiet().set_num_format(self.number(Unit::PerShare));
        let head = quiet().set_align(FormatAlign::Right).set_border_bottom(FormatBorder::Thin).set_border_color(color(INK));
        w.write_with_format(HEAD, 4, "What low and high stand for", &quiet().set_indent(1).set_border_bottom(FormatBorder::Thin).set_border_color(color(INK)))?;
        for (col, name) in (DRAWN..).zip(["To the bar", "Low part", "High part", "High, loss", "Low, loss", "Middle or high"]) {
            w.write_with_format(HEAD, col, name, &head)?;
        }
        w.write_with_format(HEAD - 1, DRAWN, "What the chart draws, from zero outwards", &quiet())?;
        let rows: Vec<(u32, [f64; 3])> = self.places.pages[i]
            .rows
            .iter()
            .map(|r| {
                let mut v = [f64::NAN; 3];
                for &(col, c) in &r.cells {
                    v[col as usize - 1] = self.get(c);
                }
                (r.row, v)
            })
            .collect();
        let known = self.m.ranges(self.s);
        // One step either way in both the discount rate and growth, and in the exit multiple.
        let ends = [("Value per share: ", [(3, 1), (1, 3)]), ("Value per share if sold", [(2, 1), (2, 3)])].map(|(table, at)| at.map(|(row, col)| self.far(table, row, col)));
        for (k, (row, mut v)) in rows.iter().copied().enumerate() {
            let label = &self.places.pages[i].rows[k].label;
            let which = ["Discounted cash flow", "The same, sold at a multiple"].iter().position(|x| x == label);
            let cells = &self.places.pages[i].rows[k].cells;
            let of = |col: u16| cells.iter().find(|x| x.0 == col).map(|x| x.1);
            let far = |c: Option<CellId>| c.filter(|c| self.places.home[c].sheet != here).map(|c| (self.cell(here, c), self.get(c)));
            let sides = match which.map(|x| ends[x].clone()) {
                Some([a, b]) => a.zip(b),
                None => far(of(1)).zip(far(of(3))),
            };
            // On a loss a higher multiple means a lower value.
            if let Some(((a, x), (b, y))) = sides {
                let missing = x.is_nan() || y.is_nan();
                (v[0], v[2]) = if missing { (f64::NAN, f64::NAN) } else { (x.min(y), x.max(y)) };
                w.write_with_format(row, 1, live(format!("MIN({a},{b})"), v[0]), &link)?;
                w.write_with_format(row, 3, live(format!("MAX({a},{b})"), v[2]), &link)?;
            }
            // A row without a middle is one bar. A missing end draws nothing. A chart stacks gains
            // and losses apart, so a bar that crosses zero is drawn in both directions.
            let n = row + 1;
            let (l, h) = (v[0], v[2]);
            let m = if v[1].is_nan() { h } else { v[1] };
            let (mid, m_) = (DRAWN + 5, letters(DRAWN + 5));
            w.write_with_format(row, mid, live(format!("IF(ISNUMBER(C{n}),C{n},D{n})"), m), &helper)?;
            for (col, (text, x)) in (DRAWN..).zip([
                (format!("MAX(B{n},0)+MIN(D{n},0)"), l.max(0.0) + h.min(0.0)),
                (format!("MAX({m_}{n},0)-MAX(B{n},0)"), m.max(0.0) - l.max(0.0)),
                (format!("MAX(D{n},0)-MAX({m_}{n},0)"), h.max(0.0) - m.max(0.0)),
                (format!("MIN({m_}{n},0)-MIN(D{n},0)"), m.min(0.0) - h.min(0.0)),
                (format!("MIN(B{n},0)-MIN({m_}{n},0)"), l.min(0.0) - m.min(0.0)),
            ]) {
                let x = if (l + m + h).is_nan() { 0.0 } else { x };
                w.write_with_format(row, col, live(format!("IF(ISNUMBER(B{n}+D{n}),{text},0)"), x), &helper)?;
            }
            if let Some(r) = known.iter().find(|r| r.label == *label) {
                w.write_with_format(row, 4, r.note, &quiet().set_indent(1))?;
            }
        }
        let (Some(first), Some(last)) = (rows.first(), rows.last()) else { return Ok(()) };
        let price = self.find("Price").expect("a valued company has a price");
        let title = last.0 + 2;
        let words = format!("Value per share by method. Today's price is ${:.2}", self.get(price));
        let text = format!("\"Value per share by method. Today's price is $\"&TEXT({},\"#,##0.00\")", self.cell(here, price));
        w.write_with_format(title, 0, Formula::new(text).set_result(words), &strong())?;
        let name = self.names[here];
        let mut chart = Chart::new(ChartType::BarStacked);
        for (col, fill) in (DRAWN..).zip([None, Some(LIGHT), Some(AMBER), Some(AMBER), Some(LIGHT)]) {
            let series = chart.add_series().set_categories((name, first.0, 0, last.0, 0)).set_values((name, first.0, col, last.0, col)).set_gap(60);
            match fill {
                Some(c) => series.set_format(ChartFormat::new().set_solid_fill(rust_xlsxwriter::ChartSolidFill::new().set_color(color(c)))),
                None => series.set_format(ChartFormat::new().set_no_fill().set_no_border()),
            };
        }
        chart.legend().set_hidden();
        // In a chart of horizontal bars, x is the axis of values.
        chart.y_axis().set_reverse().set_label_position(rust_xlsxwriter::ChartAxisLabelPosition::Low); // clear of any loss
        chart.x_axis().set_num_format("$#,##0").set_label_position(rust_xlsxwriter::ChartAxisLabelPosition::High);
        chart.set_width(1000).set_height(420);
        dress(&mut chart);
        chart.title().set_hidden(); // the cell above says it, with the price of the day
        chart.x_axis().set_major_gridlines_line(&ChartLine::new().set_color(color(BAND)));
        w.insert_chart(title + 1, 0, &chart)?;
        self.peer_review(w, here, title + 24)?;
        Ok(())
    }

    /// Lines by year, as links to the forecast, and a chart of the first two.
    fn chart(&self, name: &str, cats: (u32, u16, u16), bars: &[(u32, &str, u32)], line: Option<(u32, &str)>, title: &str, stacked: bool) -> Chart {
        let mut chart = Chart::new(if stacked { ChartType::ColumnStacked } else { ChartType::Column });
        for (row, label, fill) in bars {
            chart
                .add_series()
                .set_name(*label)
                .set_categories((name, cats.0, cats.1, cats.0, cats.2))
                .set_values((name, *row, cats.1, *row, cats.2))
                .set_gap(60)
                .set_format(ChartFormat::new().set_solid_fill(rust_xlsxwriter::ChartSolidFill::new().set_color(color(*fill))));
        }
        if let Some((row, label)) = line {
            let mut other = Chart::new(ChartType::Line);
            other
                .add_series()
                .set_name(label)
                .set_categories((name, cats.0, cats.1, cats.0, cats.2))
                .set_values((name, row, cats.1, row, cats.2))
                .set_secondary_axis(true)
                .set_format(ChartFormat::new().set_line(ChartLine::new().set_color(color(INK)).set_width(2.0)));
            // The second axis is read from the chart underneath, not from this one.
            chart.y2_axis().set_num_format("0%").set_font(&typeface(9)).set_format(ChartFormat::new().set_no_line());
            chart.combine(&other);
        }
        chart.title().set_name(title);
        chart.y_axis().set_num_format("#,##0");
        chart.legend().set_position(ChartLegendPosition::Bottom);
        chart.set_width(760).set_height(300);
        dress(&mut chart);
        chart.y_axis().set_major_gridlines_line(&ChartLine::new().set_color(color(BAND)));
        chart
    }

    /// What the app works out by drawing random futures or on a lattice, copied as numbers.
    fn copied(&mut self, w: &mut Worksheet, i: usize, id: SheetId) -> Result<(), ExportError> {
        let mut rows: Vec<(String, f64, Unit)> = vec![];
        let mut about = String::new();
        if id == SheetId::Risk {
            let sim = self.m.simulate(self.s, 20_000, 7);
            if sim.values.is_empty() {
                return Ok(());
            }
            about = format!("{} trials · {} invalid · seed 7 · static {} case · rerun after edits", sim.trials, sim.failed, self.cases[self.live].name);
            let price = self.get(self.m.keys.price);
            for q in [0.05, 0.25, 0.5, 0.75, 0.95] {
                rows.push((format!("Value per share, {:.0}th percentile", q * 100.0), sim.at(q), Unit::PerShare));
            }
            rows.push(("Mean".into(), sim.mean, Unit::PerShare));
            rows.push(("Share of futures worth more than today's price".into(), sim.above(price), Unit::Percent));
            rows.extend(sim.drivers.iter().map(|(n, x)| (format!("Share of the spread: {}", n.to_lowercase()), *x, Unit::Percent)));
        } else if let Some(c) = self.m.options(self.s) {
            about = format!("500 steps · static {} case · rerun after edits", self.cases[self.live].name);
            for x in [&c.expand, &c.abandon, &c.both, &c.project] {
                rows.push((x.label.into(), x.value, Unit::Money));
                rows.push((format!("{}, a share", x.label), x.per_share, Unit::PerShare));
            }
            rows.push(("What being able to wait adds".into(), c.waiting, Unit::Money));
        }
        if rows.is_empty() {
            return Ok(());
        }
        let mut at = self.places.pages[i].end + 1;
        w.write_with_format(at, 0, "Copied from the app: these numbers do not recalculate", &strong().set_font_color(color(AMBER)))?;
        w.write_with_format(at, 2, about, &quiet())?;
        for (label, v, unit) in rows {
            at += 1;
            w.write_with_format(at, 0, label, &quiet().set_indent(1))?;
            self.table_cell(w, at, 1, held(unit, v), &quiet().set_num_format(self.number(unit)))?;
        }
        Ok(())
    }

    fn summary(&mut self, w: &mut Worksheet) -> Result<(), ExportError> {
        let m = self.m;
        let bank = m.is_bank();
        self.title(w, &m.name, &format!("{} · valued at {} · built from its filings to {} ({})", m.ticker, m.price_date.format("%-d %b %Y"), m.balance.1.format("%-d %b %Y"), m.balance.0))?;
        w.set_column_width(0, 46)?;
        w.set_column_range_width(1, 12, 12.5)?;
        w.set_tab_color(color(AMBER));
        let heading = strong().set_font_color(color(AMBER));
        let plain_edits = m.model.ids().filter_map(|c| Some((None, c, self.was(c)?)));
        let edited: Vec<_> = plain_edits.chain(self.case_edits().into_iter().map(|(i, c, was)| (Some(i), c, was))).collect();
        if !edited.is_empty() {
            let mut words: Vec<_> = edited
                .iter()
                .take(3)
                .map(|&(i, c, was)| {
                    let x = m.model.cell(c);
                    let (now, case) = i.map_or((self.get(c), String::new()), |i: usize| (m.model.get(&self.cases[i].state, c), format!(", {}", self.cases[i].name)));
                    format!("{}{}{case} {} (was {})", x.label, x.period.as_ref().map_or(String::new(), |p| format!(" {p}")), said(x.unit, now), said(x.unit, was))
                })
                .collect();
            if edited.len() > 3 {
                words.push(format!("and {} more, marked where they are", edited.len() - 3));
            }
            let count = if edited.len() == 1 { "1 figure was".into() } else { format!("{} figures were", edited.len()) };
            w.write_with_format(HEAD - 1, 1, format!("{count} changed in the app: {}", words.join(", ")), &quiet().set_font_color(color(AMBER)))?;
        }
        let mut at = HEAD;
        w.write_with_format(at, 0, "Value per share", &strong().set_font_size(14))?;
        let v = m.keys.value;
        w.write_with_format(at, 1, live(self.cell(0, v), self.get(v)), &strong().set_font_size(18).set_font_color(color(AMBER)).set_num_format("$#,##0.00"))?;
        w.set_row_height(at, 28)?;
        for key in ["Price", "Upside", "ExitValue", "EnterpriseValue", "EquityValue", if bank { "EquityRate" } else { "Wacc" }, "TerminalGrowth", "TerminalShare"] {
            let Some(c) = self.find(key) else { continue };
            at += 1;
            w.write_with_format(at, 0, m.model.cell(c).label.as_str(), &plain().set_indent(1))?;
            self.link(w, Spot { sheet: 0, row: at, col: 1 }, c, Style::Line, false)?;
        }

        self.dashboard(w)?;
        // The years, as links.
        at += 2;
        let Some(plan) = m.sheets.iter().find(|s| s.id == SheetId::Forecast) else { return Ok(()) };
        let years = at;
        w.write_with_format(at, 0, "US$ millions", &quiet())?;
        for (j, c) in plan.columns.iter().enumerate() {
            let f = strong().set_align(FormatAlign::Right).set_border_bottom(FormatBorder::Thin).set_border_color(color(INK));
            w.write_with_format(at, j as u16 + 1, c.as_str(), &if j >= plan.actual { f.set_background_color(color(BAND)) } else { f })?;
        }
        let lines: &[(&str, Style)] = if bank {
            &[("Revenue", Style::Line), ("Growth", Style::Ratio), ("NetInterestIncome", Style::Line), ("CommonIncome", Style::Line), ("ReturnOnEquity", Style::Ratio), ("ExcessReturn", Style::Total)]
        } else {
            &[("Revenue", Style::Line), ("Growth", Style::Ratio), ("OperatingIncome", Style::Line), ("OperatingMargin", Style::Ratio), ("NetIncome", Style::Line), ("FreeCashFlow", Style::Total)]
        };
        // Where the forecast tab shows them, so that every year of a line comes from one row there.
        let forecast = self.page_of(SheetId::Forecast).expect("there is a plan") + FIRST;
        let mut row_of = HashMap::new();
        for &(key, style) in lines {
            let cells: Vec<_> = plan.columns.iter().map(|c| self.find(&format!("{key}.{c}"))).collect();
            let Some(&c) = cells.iter().rev().flatten().next() else { continue };
            at += 1;
            row_of.insert(key, at);
            w.write_with_format(at, 0, m.model.cell(c).label.as_str(), &if style == Style::Ratio { plain().set_italic().set_indent(1) } else { plain().set_indent(1) })?;
            for (j, c) in cells.iter().enumerate() {
                if let Some(c) = c {
                    let from = self.places.shown[&(forecast, *c)];
                    let text = Text { text: format!("{}!{}", self.names[from.sheet], from.cell()), link: true, odd: false };
                    self.put(w, Spot { sheet: 0, row: at, col: j as u16 + 1 }, *c, style, j >= plan.actual, Some(&text), false)?;
                }
            }
        }
        let (second, line) = if bank { ("CommonIncome", "ReturnOnEquity") } else { ("OperatingIncome", "OperatingMargin") };
        if let (Some(&a), Some(&b)) = (row_of.get("Revenue"), row_of.get(second)) {
            let words = if bank { ("Profit for common shares", "Return on equity") } else { ("Operating income", "Operating margin") };
            let chart = self.chart("Summary", (years, 1, plan.columns.len() as u16), &[(a, "Revenue", 0xD8D2C6), (b, words.0, AMBER)], row_of.get(line).map(|&r| (r, words.1)), "Reported, then forecast. US$ millions", false);
            at += 2;
            w.insert_chart(at, 0, &chart)?;
            at += 15;
        }

        at += 1;
        w.write_with_format(at, 0, "Checks", &heading)?;
        w.write_with_format(at, 2, "At most", &quiet().set_align(FormatAlign::Right))?;
        w.write_with_format(at, 3, "Tolerance in displayed units. Input limits are on Workings.", &quiet())?;
        let first = at + 1;
        let mut pass = true;
        let checks = self.checks();
        pass &= checks.iter().any(|c| c.ok.is_some());
        for c in checks {
            at += 1;
            pass &= c.ok != Some(false);
            w.write_with_format(at, 0, c.label, &plain().set_indent(1))?;
            let shown = match c.ok {
                Some(true) => "OK",
                Some(false) => "LOOK",
                None => "n/a",
            };
            let room = format!("C{}", at + 1);
            w.write_with_format(at, 1, Formula::new(c.text.replace("ROOM", &room)).set_result(shown), &strong().set_align(FormatAlign::Right))?;
            if let Some(x) = c.room {
                w.write_with_format(at, 2, x, &quiet().set_num_format("General"))?;
            }
        }
        at += 1;
        let all = format!("IF(COUNTIF(B{}:B{at},\"LOOK\")=0,\"{PASS}\",\"{FAIL}\")", first + 1);
        w.write_with_format(at, 0, "Together, as every tab shows it", &strong())?;
        w.write_with_format(at, 1, Formula::new(all).set_result(if pass { PASS } else { FAIL }), &strong().set_align(FormatAlign::Right).set_border_top(FormatBorder::Thin))?;
        self.verdict = (Spot { sheet: 0, row: at, col: 1 }, pass);
        self.status(w, 0)?;

        at += 2;
        w.write_with_format(at, 0, "How to use it", &heading)?;
        for (sample, words) in [
            (plain().set_font_color(color(BLUE)).set_background_color(color(PALE)), "Blue on yellow: an assumption. Change it and everything follows."),
            (plain().set_font_color(color(BLUE)), "Blue: a figure as filed, or a market figure."),
            (plain(), "Black: a formula."),
            (plain().set_font_color(color(GREEN)), "Green: taken from another tab."),
            (plain().set_border_left(FormatBorder::Dotted).set_border_left_color(color(AMBER)), "Dotted on its left: a formula that differs from its neighbour, such as the first forecast year."),
        ] {
            at += 1;
            w.write_with_format(at, 0, words, &sample.set_indent(1))?;
        }
        at += 1;
        w.write_with_format(at, 0, "The Cases tab chooses which case every tab shows, and compares them all.", &plain().set_indent(1))?;
        at += 1;
        w.write_with_format(at, 0, "Money and shares are in millions on every tab, so type 5 billion as 5,000.", &plain().set_indent(1))?;
        if !self.places.groups.is_empty() {
            at += 1;
            w.write_with_format(at, 0, format!("Interest depends on cash and cash on interest. The Interest tab works through that {PASSES} times, so Excel needs no special setting."), &plain().set_indent(1))?;
        }
        at += 2;
        w.write_with_format(at, 0, "Tabs", &heading)?;
        for (name, words) in self.names.clone().into_iter().skip(1).zip(self.contents()) {
            at += 1;
            w.write_url_with_format(at, 0, Url::new(format!("internal:'{name}'!A1")).set_text(name), &plain().set_indent(1).set_font_color(color(BLUE)).set_underline(rust_xlsxwriter::FormatUnderline::Single))?;
            w.write_with_format(at, 1, words, &quiet())?;
        }
        if !m.warnings.is_empty() {
            at += 2;
            w.write_with_format(at, 0, "Know before trusting it", &heading)?;
            for note in &m.warnings {
                at += 1;
                w.merge_range(at, 0, at, 9, note, &plain().set_text_wrap().set_align(FormatAlign::Top).set_indent(1))?;
                w.set_row_height(at, 13.5 * (note.chars().count() / 135 + 1) as f64)?;
            }
        }
        at += 2;
        w.write_with_format(at, 0, "A model, not advice. The arithmetic is checked; whether the forecast comes true is not something it can know.", &quiet())?;
        w.set_freeze_panes(HEAD, 0)?;
        Ok(())
    }

    fn contents(&self) -> Vec<&'static str> {
        self.places
            .pages
            .iter()
            .map(|p| match p.id {
                Some(SheetId::Filings) => "Ten years and the year to date, as filed, with ratios",
                Some(SheetId::Forecast) => "Income statement, cash flow and balance sheet, linked",
                Some(SheetId::Capital) => "The discount rate",
                Some(SheetId::Value) => "The levers, the value per share and how it moves",
                Some(SheetId::Peers) => "Multiples of similar companies",
                Some(SheetId::Buyout) => "Sources, uses, debt schedule and the sponsor's return",
                Some(SheetId::Merger) => "Price, funding, allocation and earnings per share",
                Some(SheetId::Range) => "Every method against today's price",
                Some(SheetId::Credit) => "Cover, capacity, a downturn and recovery",
                Some(SheetId::Risk) => "How far each driver can vary, and what follows",
                Some(SheetId::Options) => "Inputs to the option values",
                _ if p.name == CASES => "Which case is on show, what each assumes and what each gives",
                _ if p.name == WORKINGS => "Steps between the tabs",
                _ => "Interest and cash, worked out together in passes",
            })
            .chain(["Where every figure is, how it is worked out, and the filing it came from"])
            .collect()
    }

    /// Whether the model agrees with itself, as formulas.
    fn checks(&self) -> Vec<Check> {
        let mut out = vec![];
        // An error is a failure, except where the check had nothing to look at from the start.
        let otherwise = |ok: Option<bool>| if ok.is_none() { "n/a" } else { "LOOK" };
        if let Some(c) = self.find("ValuePerShare") {
            let text = format!("IF(ISNUMBER({}),\"OK\",\"LOOK\")", self.cell(0, c));
            out.push(Check { label: "The value per share is a number", text, ok: Some(!self.get(c).is_nan()), room: None });
        }
        // Whether all of `list` is nothing, give or take `room`.
        let zero = |label, list: String, v: &[f64], room: f64| {
            let ok = (!v.iter().any(|x| x.is_nan())).then(|| v.iter().all(|x| x.abs() < room));
            let text = format!("IFERROR(IF(AND(MAX({list})<ROOM,MIN({list})>-ROOM),\"OK\",\"LOOK\"),\"{}\")", otherwise(ok));
            Check { label, text, ok, room: Some(room) }
        };
        let (sheet, top, inputs) = self.review_inputs();
        let end = top + inputs.len() as u32;
        let invalid = inputs.iter().map(|&id| f64::from(!self.valid_input(id))).collect::<Vec<_>>();
        out.push(zero("Inputs · Required numbers within limits", format!("{}!E{}:E{}", self.names[sheet], top + 1, end), &invalid, NOTHING));
        for grid in &self.grids {
            let line = match &grid.grid.down {
                crate::Down::Lever(_) => 2,
                crate::Down::Years(rows) => rows.len() - 1,
            };
            let middle = Spot { sheet: grid.sheet, row: grid.top + 3 + line as u32, col: grid.left + 3 };
            let address = format!("{}!{}", self.names[grid.sheet], middle.cell());
            let source = self.cell(0, grid.grid.result);
            let ok = self.get(grid.grid.result).is_finite().then_some(true);
            let text = format!("IFERROR(IF(ABS({address}-{source})<ROOM,\"OK\",\"LOOK\"),\"{}\")", otherwise(ok));
            out.push(Check { label: "Table · Reference case agrees with output", text, ok, room: Some(1e-6) });
        }
        let first = cases::COMPARED + 3;
        let last = letters(self.cases.len() as u16 + 1);
        let active = format!("INDEX(Cases!C{first}:{last}{first},Cases!B{})", cases::CHOICE + 1);
        let text = format!("IFERROR(IF(ABS({active}-{})<ROOM,\"OK\",\"LOOK\"),\"LOOK\")", self.cell(0, self.m.keys.value));
        out.push(Check { label: "Table · Active case matches comparison", text, ok: Some(self.get(self.m.keys.value).is_finite()), room: Some(1e-6) });
        let millions = |c: &CellId| held(Unit::Money, self.get(*c));
        for (label, key, room) in [
            ("Coverage · At least one core test available", "NoFilingEvidence", NOTHING),
            ("Filings · No broken identities at import", "FilingFailures", NOTHING),
            ("Operations · Positive sales and margin ≤ 100%", "OperatingViolation", NOTHING),
            ("Valuation · Normalized tax within 0–100%", "TerminalTaxError", NOTHING),
            ("Deal · All integration costs allocated", "TimingError", NOTHING),
            ("Deal · Leverage covenant met every year", "LeverageBreach", NOTHING),
            ("Deal · Interest cover met every year", "CoverageBreach", NOTHING),
            ("The forecast balance sheet balances every year", "BalanceCheck", ROUNDING),
            ("The buyout balance sheet balances every year", "BuyoutCheck", ROUNDING),
            ("The buyout never needs more than its revolver", "FundingGap", NOTHING),
            ("The combined balance sheet balances", "PfCheck", ROUNDING),
            ("Excess returns and distributions give one value", "ValueCheck", 1e-3),
        ] {
            let cells: Vec<CellId> = self.m.model.ids().filter(|&c| place::stem(&self.m.model.cell(c).key) == key).collect();
            if !cells.is_empty() {
                out.push(zero(label, self.list(0, &cells), &cells.iter().map(|&c| held(self.m.model.cell(c).unit, self.get(c))).collect::<Vec<_>>(), room));
            }
        }
        if let (Some(a), Some(b)) = (self.find("UsesTotal"), self.find("SourcesTotal")) {
            let gap = millions(&a) - millions(&b);
            let ok = (!gap.is_nan()).then(|| gap.abs() < NOTHING);
            let text = format!("IFERROR(IF(ABS({}-{})<ROOM,\"OK\",\"LOOK\"),\"{}\")", self.cell(0, a), self.cell(0, b), otherwise(ok));
            out.push(Check { label: "Buyout sources equal uses", text, ok, room: Some(NOTHING) });
        }
        for (g, label) in self.places.groups.iter().zip(["Interest in the forecast has settled", "Interest in the buyout has settled"]) {
            let mut v = vec![];
            let mut rows = vec![];
            for (line, _) in g.lines.iter().enumerate().filter(|l| l.1.1) {
                rows.push(g.moved(line) + 1);
                for l in &g.loops {
                    let done = self.m.model.passes(self.s, &l.1, PASSES);
                    let i = l.1.iter().position(|c| self.places.members[c].line == line);
                    v.extend(i.map(|i| held(Unit::Money, done[PASSES - 1][i] - done[PASSES - 2][i])));
                }
            }
            let cols: Vec<u16> = g.loops.iter().map(|l| l.0).collect();
            let (a, b) = (cols.iter().min().expect("a loop has a year"), cols.iter().max().expect("a loop has a year"));
            let list = format!("{INTEREST}!{}{}:{}{}", letters(*a), rows[0], letters(*b), rows[rows.len() - 1]);
            out.push(zero(label, list, &v, NOTHING));
        }
        out
    }

    fn sources(&self, w: &mut Worksheet) -> Result<(), ExportError> {
        let m = self.m;
        self.title(w, &format!("Sources: {}", m.name), "Every figure in the model: where it is, how it is worked out, and the filing it came from")?;
        self.status(w, self.names.len() - 1)?;
        let head = strong().set_border_bottom(FormatBorder::Thin).set_border_color(color(INK));
        let widths = [("Key", 28), ("Line", 40), ("Period", 11), ("Kind", 12), ("Where", 17), ("Basis", 60), ("Tag", 44), ("Form", 8), ("Filed", 11), ("Filing", 23)];
        for (i, (h, width)) in widths.into_iter().enumerate() {
            w.write_with_format(HEAD, i as u16, h, &head)?;
            w.set_column_width(i as u16, width)?;
        }
        let (body, link) = (plain(), plain().set_font_color(color(BLUE)));
        let day = plain().set_num_format("yyyy-mm-dd").set_align(FormatAlign::Left);
        let mut row = HEAD;
        for id in m.model.ids() {
            row += 1;
            let c = m.model.cell(id);
            let kind = match c.kind {
                Kind::Input => "assumption",
                Kind::Filed if m.is_filed(id) => "filed",
                Kind::Filed => "given",
                Kind::Formula => "formula",
            };
            for (i, t) in [c.key.as_str(), &c.label, c.period.as_deref().unwrap_or(""), kind].into_iter().enumerate() {
                w.write_with_format(row, i as u16, t, &body)?;
            }
            let edited = self.edits(&[(0, id)]);
            let home = self.places.home[&id];
            let (tab, cell) = (self.names[home.sheet], home.cell());
            w.write_url_with_format(row, 4, Url::new(format!("internal:'{tab}'!{cell}")).set_text(format!("{tab}!{cell}")), &link)?;
            let by_case = self.layout.live.contains_key(&id).then(|| format!("{BY_CASE}{}{}", if c.note.is_empty() { "" } else { "; " }, c.note));
            w.write_with_format(row, 5, edited.or(by_case).as_deref().unwrap_or(&c.note), &body)?;
            let facts = m.sources.get(&id).map_or(&[][..], |s| &s.facts);
            if let Some(f) = facts.first() {
                let mut tags: Vec<&str> = facts.iter().map(|f| f.tag.as_ref()).collect();
                tags.dedup();
                w.write_with_format(row, 6, tags.join(", "), &body)?;
                w.write_with_format(row, 7, f.form.as_ref(), &body)?;
                w.write_with_format(row, 8, &ExcelDateTime::parse_from_str(&f.filed.to_string())?, &day)?;
                w.write_url_with_format(row, 9, Url::new(tieout_data::filing_url(m.cik, &f.accn)).set_text(f.accn.as_ref()), &link)?;
            }
        }
        w.autofilter(HEAD, 0, row, widths.len() as u16 - 1)?;
        w.set_freeze_panes(HEAD + 1, 1)?;
        w.set_tab_color(color(RULE));
        Ok(())
    }
}

impl CompanyModel {
    /// The model as an Excel workbook, with the cases it opens with around the plan in `s`.
    pub fn to_xlsx(&self, s: &State) -> Result<Vec<u8>, ExportError> {
        self.workbook(&self.cases(s), 0)
    }

    /// The model as an Excel workbook, with every formula live and the case at `live` on show.
    pub fn workbook(&self, cases: &[Case], live: usize) -> Result<Vec<u8>, ExportError> {
        let s = &cases[live].state;
        let places = place(self);
        let layout = cases::Layout::new(self, cases, &places);
        let names: Vec<&'static str> = ["Summary"].into_iter().chain(places.pages.iter().map(|p| p.name)).chain(["Sources"]).collect();
        let revenue = self.model.find(&format!("Revenue.{}", self.last_actual)).map_or(0.0, |c| self.model.get(s, c));
        let mut x = Export {
            m: self,
            s,
            cases,
            live,
            opened: [self.cases(&self.start), self.cases(&cases[0].state)],
            layout,
            places,
            names,
            looks: HashMap::new(),
            small: revenue < 1e9,
            tables: vec![],
            grids: vec![],
            steps: HashMap::new(),
            verdict: (Spot { sheet: 0, row: 0, col: 0 }, false),
        };
        x.plan_tables();

        let mut book = Workbook::new();
        // The day of the price, not the hour of the export: the same model gives the same file.
        let made = ExcelDateTime::parse_from_str(&self.price_date.to_string())?;
        book.set_properties(&DocProperties::new().set_title(format!("{} valuation", self.name)).set_author("Tieout").set_creation_datetime(&made));
        let mut sheets: Vec<Worksheet> = (0..x.names.len()).map(|_| Worksheet::new()).collect();
        for (w, name) in sheets.iter_mut().zip(&x.names) {
            w.set_name(*name)?;
        }
        x.summary(&mut sheets[0])?;
        for i in 0..x.places.pages.len() {
            let w = &mut sheets[i + FIRST];
            match x.places.pages[i].name {
                CASES => x.choose(w)?,
                INTEREST => x.passes(w, i + FIRST)?,
                _ => x.page(w, i)?,
            }
            x.sensitivities(w, i + FIRST)?;
        }
        if let Some(i) = x.page_of(SheetId::Range) {
            x.range(&mut sheets[i + FIRST], i)?;
        }
        for id in [SheetId::Risk, SheetId::Options] {
            if let Some(i) = x.page_of(id) {
                x.copied(&mut sheets[i + FIRST], i, id)?;
            }
        }
        x.input_review(&mut sheets)?;
        x.sources(sheets.last_mut().expect("there are always tabs"))?;
        for w in sheets {
            book.push_worksheet(w);
        }
        finish(&book.save_to_buffer()?, &x.tables)
    }
}

/// Adds what the writer has no option for: data tables.
fn finish(bytes: &[u8], tables: &[DataTable]) -> Result<Vec<u8>, ExportError> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes))?;
    let mut out = zip::ZipWriter::new(Cursor::new(vec![]));
    let mut done = 0;
    for i in 0..zip.len() {
        let mut f = zip.by_index(i)?;
        let name = f.name()?.into_owned();
        let mut data = vec![];
        f.read_to_end(&mut data)?;
        let here: Vec<&DataTable> = tables.iter().filter(|t| name == format!("xl/worksheets/sheet{}.xml", t.sheet + 1)).collect();
        if !here.is_empty() {
            let mut text = String::from_utf8_lossy(&data).into_owned();
            for t in here {
                // The formula goes before the value, in place of whatever stands for a missing one.
                let Some(start) = text.find(&format!("<c r=\"{}\" ", t.first)) else { continue };
                let (Some(open), Some(value)) = (text[start..].find('>'), text[start..].find("<v>")) else { continue };
                text.replace_range(start + open + 1..start + value, &t.formula);
                // The rest of the table has values only. A formula there would outlast the figure it waits for.
                for cell in &t.rest {
                    let Some(start) = text.find(&format!("<c r=\"{cell}\" ")) else { continue };
                    let end = start + text[start..].find("</c>").unwrap_or(0);
                    if let Some(f) = text[start..end].find("<f>NA()</f>") {
                        text.replace_range(start + f..start + f + "<f>NA()</f>".len(), "");
                    }
                }
                done += 1;
            }
            data = text.into_bytes();
        }
        out.start_file(name, zip::write::SimpleFileOptions::default())?;
        out.write_all(&data)?;
    }
    if done != tables.len() {
        return Err(ExportError("the tables could not be added".into()));
    }
    Ok(out.finish()?.into_inner())
}
