//! The model as a workbook a person can read, change and check: a tab for each screen,
//! every figure in one place, and every formula live.

mod formula;
mod place;

use std::collections::HashMap;
use std::io::{Cursor, Read, Write};

use rust_xlsxwriter::{
    Chart, ChartFont, ChartFormat, ChartLegendPosition, ChartLine, ChartType, Color, ConditionalFormatFormula, DataValidation, DataValidationRule, DocProperties, ExcelDateTime, Format, FormatAlign, FormatBorder, Formula, Url,
    Workbook, Worksheet, XlsxError,
};
use tieout_engine::{CellId, Expr, Kind, State, Unit};

use crate::company::CompanyModel;
use crate::layout::{SheetId, Style};
use formula::{Spot, Writer, letters};
use place::{FIRST, HEAD, Places, place};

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
/// Column of the range tab where the figures behind its chart begin.
const DRAWN: u16 = 11;

/// How far the sensitivity tables step away from the plan, in the discount rate and in growth.
const STEPS: [f64; 5] = [-0.01, -0.005, 0.0, 0.005, 0.01];
/// Rows the two sensitivity tables take up, with their headings and a gap.
const FLOW_ROWS: u32 = 10;
const SOLD_ROWS: u32 = 5;
/// Assets may differ from claims by what the filed statements were rounded to.
const ROUNDING: f64 = 5e6;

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
    s: &'a State,
    places: Places,
    names: Vec<&'static str>,
    looks: HashMap<Look, Format>,
    /// Whether money needs a decimal to be worth reading in millions.
    small: bool,
    tables: Vec<DataTable>,
    /// What the sensitivity tables vary: a cell beside each lever, added wherever a formula uses the lever.
    /// Excel changes it while it fills a table, so nothing the table shows may depend on the lever itself.
    steps: HashMap<CellId, Spot>,
    /// The switch that clears an error caught in a loop, once the summary has placed it.
    breaker: Option<String>,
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
            Unit::Money if self.small => "#,##0.0,,_);(#,##0.0,,);\"–\"_)",
            Unit::Money => "#,##0,,_);(#,##0,,);\"–\"_)",
            Unit::Shares => "#,##0.0,,_);(#,##0.0,,);\"–\"_)",
            Unit::Percent => "0.0%_);(0.0%);\"–\"_)",
            Unit::Multiple => "0.0\"x\"_);(0.0\"x\");\"–\"_)",
            Unit::PerShare => "$#,##0.00_);($#,##0.00);\"–\"_)",
            Unit::Days => "0.0_);(0.0);\"–\"_)",
            Unit::Number => "0.00_);(0.00);\"–\"_)",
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
        self.looks.insert(l, f.clone());
        f
    }

    fn text(&self, here: usize, e: &Expr) -> String {
        Writer { at: &|c| self.places.home[&c], names: &self.names, here, plus: &|c| self.steps.get(&c).copied() }.text(e)
    }

    fn cell(&self, here: usize, c: CellId) -> String {
        Writer { at: &|c| self.places.home[&c], names: &self.names, here, plus: &|_| None }.cell(c)
    }

    /// Writes a cell where it lives, or a link to it anywhere else.
    fn put(&mut self, w: &mut Worksheet, here: Spot, id: CellId, style: Style, forecast: bool) -> Result<(), ExportError> {
        let c = self.m.model.cell(id);
        let v = self.get(id);
        let home = self.places.home[&id];
        let (ink, text) = if home != here {
            (if home.sheet == here.sheet { Ink::Formula } else { Ink::Link }, Some(self.cell(here.sheet, id)))
        } else {
            match (c.kind, &c.expr) {
                (Kind::Formula, Expr::Cell(x)) if self.places.home[x].sheet != here.sheet && !self.steps.contains_key(x) => (Ink::Link, Some(self.cell(here.sheet, *x))),
                (Kind::Formula, e) => {
                    let text = self.text(here.sheet, e);
                    (Ink::Formula, Some(match (c.loop_start(), &self.breaker) {
                        (Some(start), Some(switch)) => format!("IF({switch}>0,{start},{text})"),
                        _ => text,
                    }))
                }
                (Kind::Input, _) => (Ink::Assumption, None),
                (Kind::Filed, _) => (Ink::Typed, None),
            }
        };
        let mut f = self.look(Look { unit: c.unit, ink, style, forecast });
        if c.unit == Unit::Number && ink == Ink::Formula && self.get(id) >= 2.0 && self.get(id).fract() == 0.0 {
            f = f.set_num_format("0_)"); // a count
        }
        if ink == Ink::Assumption {
            // Text in place of a number would spread an error through the whole model.
            let rule = DataValidation::new()
                .allow_decimal_number(DataValidationRule::Between(-1e15, 1e15))
                .set_error_title("A number is needed")?
                .set_error_message("Type a number, such as 5% or 0.05. Money is in dollars, not millions.")?;
            w.add_data_validation(here.row, here.col, here.row, here.col, &rule)?;
        }
        match text {
            Some(t) if t.len() > 8000 => return Err(ExportError(format!("the formula for {} is too long for Excel", c.key))),
            Some(t) => w.write_with_format(here.row, here.col, live(t, v), &f)?,
            // A blank would count as zero in Excel. A missing figure must not.
            None if v.is_nan() => w.write_with_format(here.row, here.col, live("NA()".into(), v), &f)?,
            None => w.write_with_format(here.row, here.col, v, &f)?,
        };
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
            _ => "Steps no screen shows. US$ and shares in millions, except per share",
        };
        let name = self.places.pages[i].name;
        self.title(w, &format!("{name}: {}", self.m.name), about)?;
        w.set_column_width(0, 46)?;
        w.set_column_range_width(1, 30, 12.5)?;

        let wrap = self.places.pages[i].id == Some(SheetId::Peers);
        for h in &self.places.pages[i].heads {
            let base = strong().set_align(FormatAlign::Right).set_border_bottom(FormatBorder::Thin).set_border_color(color(INK));
            for (j, n) in h.names.iter().enumerate() {
                let mut f = if j >= h.actual { base.clone().set_background_color(color(BAND)) } else { base.clone() };
                if wrap {
                    f = f.set_text_wrap();
                }
                w.write_with_format(h.row, j as u16 + 1, n.as_str(), &f)?;
            }
            if wrap {
                w.set_row_height(h.row, 40)?;
            }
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
                self.put(w, Spot { sheet, row: r.row, col }, c, r.style, col > r.actual)?;
            }
            if let Some(words) = self.edits(&r.cells) {
                let col = r.basis.map_or_else(|| r.cells.iter().map(|x| x.0).max().unwrap_or(0) + 1, |b| b.0);
                w.write_with_format(r.row, col, words, &quiet().set_font_color(color(AMBER)).set_indent(1))?;
            } else if let Some((col, c)) = r.basis.filter(|(_, c)| !self.m.model.cell(*c).note.is_empty()) {
                w.write_with_format(r.row, col, self.m.model.cell(c).note.as_str(), &quiet().set_indent(1))?;
            }
        }
        // A missing figure is shown, but quietly. Excel may have its own word for the error.
        let p0 = &self.places.pages[i];
        w.add_conditional_format(HEAD, 1, p0.end + 40, 30, &ConditionalFormatFormula::new().set_rule(format!("ISERROR(B{})", HEAD + 1).as_str()).set_format(Format::new().set_font_color(color(RULE))))?;
        let only_table = p0.heads.len() == 1 && !p0.heads[0].names.is_empty();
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

    fn page_of(&self, id: SheetId) -> Option<usize> {
        self.places.pages.iter().position(|p| p.id == Some(id))
    }

    /// What an assumption was before it was changed in the app.
    fn was(&self, c: CellId) -> Option<f64> {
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

    fn exit_lever(&self) -> Option<CellId> {
        self.find("ExitValue").and(self.find("ExitShift").or(self.find("ExitMultiple")))
    }

    /// Below the two tables, the cells they vary. The formulas are written first, so this has to be known before.
    fn plan_steps(&mut self) {
        let Some(i) = self.page_of(SheetId::Value) else { return };
        let mut row = self.places.pages[i].end + 1 + FLOW_ROWS + if self.exit_lever().is_some() { SOLD_ROWS } else { 0 } + 2;
        for c in [Some(self.m.keys.wacc_shift), Some(self.m.keys.terminal_growth), self.exit_lever()].into_iter().flatten() {
            self.steps.insert(c, Spot { sheet: i + FIRST, row, col: 1 });
            row += 1;
        }
    }

    /// Value per share across two assumptions, and across the exit multiple, as Excel data tables.
    /// Returns the cells the range of values takes its ends from: low and high for each.
    fn sensitivities(&mut self, w: &mut Worksheet, i: usize) -> Result<[[(String, f64); 2]; 2], ExportError> {
        let (m, s) = (self.m, self.s);
        let here = i + FIRST;
        let own = |x: &Self, c: CellId| x.places.home[&c].cell();
        let axis = |f: &str| strong().set_font_color(color(BLUE)).set_num_format(f).set_align(FormatAlign::Right);
        let money = plain().set_num_format(self.number(Unit::PerShare));
        let heading = strong().set_font_color(color(AMBER));
        let mut top = self.places.pages[i].end + 1;
        let at = |row: u32, col: u16| format!("{}{}", letters(col), row + 1);
        let block = |rows: std::ops::Range<u32>| rows.flat_map(|r| (1..6).map(move |c| at(r, c))).skip(1).collect::<Vec<_>>();
        let result = |x: &Self, w: &mut Worksheet, row: u32, k: u16, v: f64, plan: bool| {
            let f = if plan { money.clone().set_bold().set_background_color(color(BAND)) } else { money.clone() };
            x.table_cell(w, row, k + 1, v, &f)
        };
        // The headings are steps, so the tables stay around the plan when a lever is changed. The line above shows where that is.
        let across = |x: &Self, w: &mut Worksheet, row: u32, lever: CellId, steps: &[f64; 5], unit: Unit, step: &str| -> Result<(), ExportError> {
            w.write_with_format(row, 0, x.m.model.cell(lever).label.as_str(), &quiet().set_align(FormatAlign::Right))?;
            for (k, d) in steps.iter().enumerate() {
                let k = k as u16 + 1;
                w.write_with_format(row, k, live(format!("{}+{}", own(x, lever), at(row + 1, k)), x.get(lever) + d), &quiet().set_num_format(x.number(unit)))?;
                w.write_with_format(row + 1, k, *d, &axis(step).set_border_bottom(FormatBorder::Thin))?;
            }
            Ok(())
        };

        let (rate, growth) = (m.keys.wacc_shift, m.keys.terminal_growth);
        w.write_with_format(top, 0, "Value per share if the discount rate and long-run growth were different", &heading)?;
        across(self, w, top + 1, growth, &STEPS, Unit::Percent, "+0.0%_);-0.0%_);\"as modelled\"_)")?;
        w.write_with_format(top + 2, 0, live(own(self, m.keys.value), self.get(m.keys.value)), &quiet().set_num_format("\"Change →\"").set_align(FormatAlign::Right))?;
        let grid = m.grid(s, &STEPS, &STEPS);
        let first = top + 3;
        for (k, d) in STEPS.iter().enumerate() {
            let row = first + k as u32;
            w.write_with_format(row, 0, *d, &axis("+0.0%\" on the discount rate\";-0.0%\" on the discount rate\";\"Discount rate as modelled\""))?;
            for (j, v) in grid[k].iter().enumerate() {
                result(self, w, row, j as u16, *v, k == 2 && j == 2)?;
            }
        }
        self.tables.push(DataTable {
            sheet: here,
            first: at(first, 1),
            rest: block(first..first + 5),
            formula: format!("<f t=\"dataTable\" ref=\"{}:{}\" dt2D=\"1\" dtr=\"1\" r1=\"{}\" r2=\"{}\"/>", at(first, 1), at(first + 4, 5), self.steps[&growth].cell(), self.steps[&rate].cell()),
        });
        let far = |x: &Self, row: u32, col: u16, v: f64| (format!("{}!{}", x.names[here], at(row, col)), v);
        let flow = [far(self, first + 3, 2, grid[3][1]), far(self, first + 1, 4, grid[1][3])];

        top += FLOW_ROWS;
        let mut sold = [(String::new(), f64::NAN), (String::new(), f64::NAN)];
        if let (Some(lever), Some(value)) = (self.exit_lever(), self.find("ExitValue")) {
            let steps = [-2.0, -1.0, 0.0, 1.0, 2.0].map(|k| k * if m.is_bank() { 0.1 } else { 1.0 });
            w.write_with_format(top, 0, "Value per share if it were sold at a different multiple", &heading)?;
            across(self, w, top + 1, lever, &steps, Unit::Multiple, "+0.0\"x\"_);-0.0\"x\"_);\"as modelled\"_)")?;
            w.write_with_format(top + 3, 0, live(own(self, value), self.get(value)), &quiet().set_num_format("\"Value per share\"").set_align(FormatAlign::Right))?;
            let mut t = s.clone();
            for (k, d) in (0u16..).zip(steps) {
                m.model.set(&mut t, &[(lever, self.get(lever) + d)]);
                let v = m.model.get(&t, value);
                result(self, w, top + 3, k, v, k == 2)?;
                if k == 1 || k == 3 {
                    sold[usize::from(k == 3)] = far(self, top + 3, k + 1, v);
                }
            }
            self.tables.push(DataTable {
                sheet: here,
                first: at(top + 3, 1),
                rest: block(top + 3..top + 4),
                formula: format!("<f t=\"dataTable\" ref=\"{}:{}\" dt2D=\"0\" dtr=\"1\" r1=\"{}\"/>", at(top + 3, 1), at(top + 3, 5), self.steps[&lever].cell()),
            });
            top += SOLD_ROWS;
        }
        w.write_with_format(top, 0, "Excel fills these tables by running the whole model again, and they follow every change.", &quiet())?;
        w.write_with_format(top + 1, 0, "Varied by Excel while it fills them. Leave at zero", &quiet())?;
        let zero = DataValidation::new()
            .allow_decimal_number(DataValidationRule::EqualTo(0.0))
            .set_error_title("Leave this at zero")?
            .set_error_message("The tables above use this cell. To change the assumption, change it under Levers.")?;
        let mut steps: Vec<_> = self.steps.iter().collect();
        steps.sort_by_key(|x| x.1.row); // the same model gives the same file
        for (&lever, spot) in steps {
            w.write_with_format(spot.row, 0, m.model.cell(lever).label.as_str(), &quiet().set_indent(1))?;
            w.write_with_format(spot.row, spot.col, 0.0, &quiet().set_num_format("0"))?;
            w.add_data_validation(spot.row, spot.col, spot.row, spot.col, &zero)?;
        }
        Ok([flow, sold])
    }

    fn table_cell(&self, w: &mut Worksheet, row: u32, col: u16, v: f64, f: &Format) -> Result<(), ExportError> {
        if v.is_finite() { w.write_with_format(row, col, v, f)? } else { w.write_with_format(row, col, live("NA()".into(), v), f)? };
        Ok(())
    }

    /// The ends that need the model run again, and the chart.
    fn range(&mut self, w: &mut Worksheet, i: usize, ends: [[(String, f64); 2]; 2]) -> Result<(), ExportError> {
        let here = i + FIRST;
        let link = self.look(Look { unit: Unit::PerShare, ink: Ink::Link, style: Style::Line, forecast: false });
        let helper = quiet().set_num_format(self.number(Unit::PerShare));
        let head = quiet().set_align(FormatAlign::Right).set_border_bottom(FormatBorder::Thin).set_border_color(color(INK));
        w.write_with_format(HEAD, 4, "What low and high stand for", &quiet().set_indent(1).set_border_bottom(FormatBorder::Thin).set_border_color(color(INK)))?;
        for (col, name) in (DRAWN..).zip(["To the bar", "Low part", "High part", "High, loss", "Low, loss"]) {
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
        for (k, (row, mut v)) in rows.iter().copied().enumerate() {
            let label = &self.places.pages[i].rows[k].label;
            let which = ["Discounted cash flow", "The same, sold at a multiple"].iter().position(|x| x == label);
            let cells = &self.places.pages[i].rows[k].cells;
            let of = |col: u16| cells.iter().find(|x| x.0 == col).map(|x| x.1);
            let far = |c: Option<CellId>| c.filter(|c| self.places.home[c].sheet != here).map(|c| (self.cell(here, c), self.get(c)));
            let sides = match which.map(|x| ends[x].clone()) {
                Some([a, b]) => (!a.0.is_empty()).then_some((a, b)),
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
            let mid = if of(2).is_some() { ('C', v[1]) } else { ('D', v[2]) };
            let (l, m, h) = (v[0], mid.1, v[2]);
            let m_ = mid.0;
            for (col, (text, x)) in (DRAWN..).zip([
                (format!("MAX(B{n},0)+MIN(D{n},0)"), l.max(0.0) + h.min(0.0)),
                (format!("MAX({m_}{n},0)-MAX(B{n},0)"), m.max(0.0) - l.max(0.0)),
                (format!("MAX(D{n},0)-MAX({m_}{n},0)"), h.max(0.0) - m.max(0.0)),
                (format!("MIN({m_}{n},0)-MIN(D{n},0)"), m.min(0.0) - h.min(0.0)),
                (format!("MIN(B{n},0)-MIN({m_}{n},0)"), l.min(0.0) - m.min(0.0)),
            ]) {
                let x = if (l + m + h).is_nan() { 0.0 } else { x };
                w.write_with_format(row, col, live(format!("IF(ISNUMBER(B{n}+{m_}{n}+D{n}),{text},0)"), x), &helper)?;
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
        chart.y_axis().set_num_format("#,##0,,");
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
            about = format!("{},000 random futures, run in the app", sim.trials / 1000);
            let price = self.get(self.m.keys.price);
            for q in [0.05, 0.25, 0.5, 0.75, 0.95] {
                rows.push((format!("Value per share, {:.0}th percentile", q * 100.0), sim.at(q), Unit::PerShare));
            }
            rows.push(("Mean".into(), sim.mean, Unit::PerShare));
            rows.push(("Share of futures worth more than today's price".into(), sim.above(price), Unit::Percent));
            rows.extend(sim.drivers.iter().map(|(n, x)| (format!("Share of the spread: {}", n.to_lowercase()), *x, Unit::Percent)));
        } else if let Some(c) = self.m.options(self.s) {
            about = "Priced in the app on a lattice of 500 steps".into();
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
            self.table_cell(w, at, 1, v, &quiet().set_num_format(self.number(unit)))?;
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
        let edited: Vec<_> = m.model.ids().filter_map(|c| Some((c, self.was(c)?))).collect();
        if !edited.is_empty() {
            let mut words: Vec<_> = edited
                .iter()
                .take(3)
                .map(|&(c, was)| {
                    let x = m.model.cell(c);
                    format!("{}{} {} (was {})", x.label, x.period.as_ref().map_or(String::new(), |p| format!(" {p}")), said(x.unit, self.get(c)), said(x.unit, was))
                })
                .collect();
            if edited.len() > 3 {
                words.push(format!("and {} more, marked in Sources", edited.len() - 3));
            }
            let count = if edited.len() == 1 { "1 figure was".into() } else { format!("{} figures were", edited.len()) };
            w.write_with_format(HEAD - 1, 0, format!("{count} changed in the app: {}", words.join(", ")), &quiet().set_font_color(color(AMBER)))?;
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
            self.put(w, Spot { sheet: 0, row: at, col: 1 }, c, Style::Line, false)?;
        }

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
        let mut row_of = HashMap::new();
        for &(key, style) in lines {
            let cells: Vec<_> = plan.columns.iter().map(|c| self.find(&format!("{key}.{c}"))).collect();
            let Some(&c) = cells.iter().rev().flatten().next() else { continue };
            at += 1;
            row_of.insert(key, at);
            w.write_with_format(at, 0, m.model.cell(c).label.as_str(), &if style == Style::Ratio { plain().set_italic().set_indent(1) } else { plain().set_indent(1) })?;
            for (j, c) in cells.iter().enumerate() {
                if let Some(c) = c {
                    self.put(w, Spot { sheet: 0, row: at, col: j as u16 + 1 }, *c, style, j >= plan.actual)?;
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
        let first = at + 1;
        let mut worst = true;
        for (label, text, ok) in self.checks() {
            at += 1;
            worst &= ok != Some(false);
            w.write_with_format(at, 0, label, &plain().set_indent(1))?;
            let shown = match ok {
                Some(true) => "OK",
                Some(false) => "LOOK",
                None => "n/a",
            };
            w.write_with_format(at, 1, Formula::new(text).set_result(shown), &strong().set_align(FormatAlign::Right))?;
        }
        at += 1;
        let all = format!("IF(COUNTIF(B{}:B{at},\"LOOK\")=0,\"All pass\",\"Look above\")", first + 1);
        w.write_with_format(at, 0, "Together", &strong())?;
        w.write_with_format(at, 1, Formula::new(all).set_result(if worst { "All pass" } else { "Look above" }), &strong().set_align(FormatAlign::Right).set_border_top(FormatBorder::Thin))?;

        at += 2;
        w.write_with_format(at, 0, "How to use it", &heading)?;
        for (sample, words) in [
            (plain().set_font_color(color(BLUE)).set_background_color(color(PALE)), "Blue on yellow: an assumption. Change it and everything follows."),
            (plain().set_font_color(color(BLUE)), "Blue: a figure as filed, or a market figure."),
            (plain(), "Black: a formula."),
            (plain().set_font_color(color(GREEN)), "Green: taken from another tab."),
        ] {
            at += 1;
            w.write_with_format(at, 0, words, &sample.set_indent(1))?;
        }
        at += 1;
        w.write_with_format(at, 0, "Money is held in dollars and shown in millions, so type 5 billion as 5,000,000,000.", &plain().set_indent(1))?;
        if m.model.ids().any(|c| m.model.cell(c).loop_start().is_some()) {
            at += 1;
            w.write_with_format(at, 0, "Interest depends on cash and cash on interest, so iterative calculation is switched on in this workbook.", &plain().set_indent(1))?;
            at += 1;
            w.write_with_format(at, 0, "Circuit breaker for that loop", &plain().set_indent(1))?;
            w.write_with_format(at, 1, 0.0, &plain().set_font_color(color(BLUE)).set_background_color(color(PALE)))?;
            w.write_with_format(at, 2, "Excel keeps an error that gets into a loop. Mend its cause, then type 1 here, and 0 again.", &quiet())?;
            self.breaker = Some(format!("Summary!B{}", at + 1));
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
                _ => "Steps between the tabs",
            })
            .chain(["Where every figure is, how it is worked out, and the filing it came from"])
            .collect()
    }

    /// Whether the model agrees with itself, as formulas. `None` when there is nothing to compare.
    fn checks(&self) -> Vec<(&'static str, String, Option<bool>)> {
        let mut out = vec![];
        // An error is a failure, except where the check had nothing to look at from the start.
        let otherwise = |ok: Option<bool>| if ok.is_none() { "n/a" } else { "LOOK" };
        if let Some(c) = self.find("ValuePerShare") {
            out.push(("The value per share is a number", format!("IF(ISNUMBER({}),\"OK\",\"LOOK\")", self.cell(0, c)), Some(!self.get(c).is_nan())));
        }
        let zero = |cells: Vec<CellId>, room: f64| {
            let v: Vec<f64> = cells.iter().map(|&c| self.get(c)).collect();
            let refs: Vec<String> = cells.iter().map(|&c| self.cell(0, c)).collect();
            let list = refs.join(",");
            let ok = (!v.iter().any(|x| x.is_nan())).then(|| v.iter().all(|x| x.abs() < room));
            (format!("IFERROR(IF(AND(MAX({list})<{room},MIN({list})>-{room}),\"OK\",\"LOOK\"),\"{}\")", otherwise(ok)), ok)
        };
        let years = |key: &str| self.m.model.ids().filter(|&c| self.m.model.cell(c).key.strip_prefix(key).is_some_and(|r| r.starts_with('.'))).collect::<Vec<_>>();
        for (label, key, room) in [
            ("The forecast balance sheet balances every year", "BalanceCheck", ROUNDING),
            ("The buyout balance sheet balances every year", "BuyoutCheck", ROUNDING),
            ("The buyout never needs more than its revolver", "FundingGap", 1.0),
        ] {
            let cells = years(key);
            if !cells.is_empty() {
                let (text, ok) = zero(cells, room);
                out.push((label, text, ok));
            }
        }
        for (label, key, room) in [("The combined balance sheet balances", "PfCheck", ROUNDING), ("Excess returns and distributions give one value", "ValueCheck", 1e3)] {
            if let Some(c) = self.find(key) {
                let (text, ok) = zero(vec![c], room);
                out.push((label, text, ok));
            }
        }
        if let (Some(a), Some(b)) = (self.find("UsesTotal"), self.find("SourcesTotal")) {
            let (x, y) = (self.get(a), self.get(b));
            let ok = (!(x - y).is_nan()).then(|| (x - y).abs() < 1.0);
            out.push(("Buyout sources equal uses", format!("IFERROR(IF(ABS({}-{})<1,\"OK\",\"LOOK\"),\"{}\")", self.cell(0, a), self.cell(0, b), otherwise(ok)), ok));
        }
        out
    }

    fn sources(&self, w: &mut Worksheet) -> Result<(), ExportError> {
        let m = self.m;
        self.title(w, &format!("Sources: {}", m.name), "Every figure in the model: where it is, how it is worked out, and the filing it came from")?;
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
                Kind::Filed => "filed",
                Kind::Formula => "formula",
            };
            for (i, t) in [c.key.as_str(), &c.label, c.period.as_deref().unwrap_or(""), kind].into_iter().enumerate() {
                w.write_with_format(row, i as u16, t, &body)?;
            }
            let edited = self.edits(&[(0, id)]);
            let home = self.places.home[&id];
            let (tab, cell) = (self.names[home.sheet], home.cell());
            w.write_url_with_format(row, 4, Url::new(format!("internal:'{tab}'!{cell}")).set_text(format!("{tab}!{cell}")), &link)?;
            w.write_with_format(row, 5, edited.as_deref().unwrap_or(&c.note), &body)?;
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
    /// The model as an Excel workbook, with every formula live.
    pub fn to_xlsx(&self, s: &State) -> Result<Vec<u8>, ExportError> {
        let places = place(self);
        let names: Vec<&'static str> = ["Summary"].into_iter().chain(places.pages.iter().map(|p| p.name)).chain(["Sources"]).collect();
        let revenue = self.model.find(&format!("Revenue.{}", self.last_actual)).map_or(0.0, |c| self.model.get(s, c));
        let mut x = Export { m: self, s, places, names, looks: HashMap::new(), small: revenue < 1e9, tables: vec![], steps: HashMap::new(), breaker: None };
        x.plan_steps();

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
            x.page(&mut sheets[i + FIRST], i)?;
        }
        if let Some(i) = x.page_of(SheetId::Value) {
            let ends = x.sensitivities(&mut sheets[i + FIRST], i)?;
            if let Some(i) = x.page_of(SheetId::Range) {
                x.range(&mut sheets[i + FIRST], i, ends)?;
            }
        }
        for id in [SheetId::Risk, SheetId::Options] {
            if let Some(i) = x.page_of(id) {
                x.copied(&mut sheets[i + FIRST], i, id)?;
            }
        }
        x.sources(sheets.last_mut().expect("there are always tabs"))?;
        for w in sheets {
            book.push_worksheet(w);
        }
        finish(&book.save_to_buffer()?, &x.tables)
    }
}

/// Adds what the writer has no option for: iterative calculation, and data tables.
fn finish(bytes: &[u8], tables: &[DataTable]) -> Result<Vec<u8>, ExportError> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes))?;
    let mut out = zip::ZipWriter::new(Cursor::new(vec![]));
    let mut done = 0;
    for i in 0..zip.len() {
        let mut f = zip.by_index(i)?;
        let name = f.name().to_string();
        let mut data = vec![];
        f.read_to_end(&mut data)?;
        let here: Vec<&DataTable> = tables.iter().filter(|t| name == format!("xl/worksheets/sheet{}.xml", t.sheet + 1)).collect();
        if name == "xl/workbook.xml" {
            let text = String::from_utf8_lossy(&data);
            let new = text.replacen("<calcPr ", "<calcPr iterate=\"1\" iterateCount=\"1000\" iterateDelta=\"1E-9\" ", 1);
            done += usize::from(new != text);
            data = new.into_bytes();
        } else if !here.is_empty() {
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
    if done != tables.len() + 1 {
        return Err(ExportError("the workbook's settings could not be changed".into()));
    }
    Ok(out.finish()?.into_inner())
}
