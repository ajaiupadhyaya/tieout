//! A workbook with live formulas: one row per cell of the model.

use std::io::{Cursor, Read, Write};

use rust_xlsxwriter::{Color, Format, Formula, Workbook, XlsxError};
use tieout_engine::{BinOp, CellId, Expr, Kind, State, Unit};

use crate::company::CompanyModel;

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

/// First model row, counting from zero, on the Model sheet.
const TOP: usize = 1;

fn at(c: CellId) -> String {
    format!("D{}", c.index() + TOP + 1)
}

/// Every operation is bracketed, so no spreadsheet's precedence rules matter.
fn formula(e: &Expr) -> String {
    match e {
        Expr::Num(x) if x.is_finite() => format!("({x:?})"),
        Expr::Num(_) => "NA()".into(),
        Expr::Cell(c) => at(*c),
        Expr::Neg(a) => format!("(-{})", formula(a)),
        Expr::Exp(a) => format!("EXP({})", formula(a)),
        Expr::Sum(v) if v.is_empty() => "0".into(),
        Expr::Sum(v) => format!("({})", v.iter().map(formula).collect::<Vec<_>>().join("+")),
        Expr::IfGt(v) => format!("IF({}>{},{},{})", formula(&v[0]), formula(&v[1]), formula(&v[2]), formula(&v[3])),
        Expr::IfErr(a, b) => format!("IFERROR({},{})", formula(a), formula(b)),
        // Function 16 is PERCENTILE.INC; option 6 leaves errors out. It takes one range.
        Expr::Quantile(q, v) => {
            assert!(v.windows(2).all(|w| w[1].index() == w[0].index() + 1), "a quantile is taken over neighbouring rows");
            match (v.first(), v.last()) {
                (Some(a), Some(b)) => format!("_xlfn.AGGREGATE(16,6,{}:{},{q:?})", at(*a), at(*b)),
                _ => "NA()".into(),
            }
        }
        Expr::Bin(op, a, b) => {
            let (a, b) = (formula(a), formula(b));
            match op {
                BinOp::Add => format!("({a}+{b})"),
                BinOp::Sub => format!("({a}-{b})"),
                BinOp::Mul => format!("({a}*{b})"),
                BinOp::Div => format!("({a}/{b})"),
                BinOp::Pow => format!("({a}^{b})"),
                BinOp::Min => format!("MIN({a},{b})"),
                BinOp::Max => format!("MAX({a},{b})"),
            }
        }
    }
}

impl CompanyModel {
    /// The model as an Excel workbook, with every formula live.
    pub fn to_xlsx(&self, s: &State) -> Result<Vec<u8>, ExportError> {
        let mut book = Workbook::new();
        let head = Format::new().set_bold();
        let about = book.add_worksheet().set_name("About")?;
        about.set_column_width(0, 28)?;
        about.set_column_width(1, 90)?;
        let day = |d: chrono::NaiveDate| d.to_string();
        let facts = [
            ("Company", self.name.clone()),
            ("Ticker", self.ticker.clone()),
            ("Last annual report", self.last_actual.clone()),
            ("Fiscal year end", day(self.year_end)),
            ("Starting balance sheet", self.balance.0.clone()),
            ("Starting balance sheet date", day(self.balance.1)),
            ("Price date", day(self.price_date)),
            ("Forecast years", self.forecast_labels.join(" ")),
            (
                "Calculation",
                if self.is_bank() {
                    "Every forecast and value is a live formula."
                } else {
                    "Interest depends on cash and cash on interest, so iterative calculation is switched on in this workbook."
                }
                .into(),
            ),
            ("Colours", "Teal: assumption, change freely. Black: formula or filed figure.".into()),
        ];
        let mut row = 0;
        for (k, v) in facts.into_iter().chain(self.warnings.iter().map(|w| ("Note", w.clone()))) {
            about.write_with_format(row, 0, k, &head)?;
            about.write(row, 1, v)?;
            row += 1;
        }

        let sheet = book.add_worksheet().set_name("Model")?;
        for (i, (h, w)) in [("Line", 40), ("Period", 10), ("Kind", 9), ("Value", 18), ("Key", 32), ("Basis", 70), ("Filing", 24)].into_iter().enumerate() {
            sheet.write_with_format(0, i as u16, h, &head)?;
            sheet.set_column_width(i as u16, w)?;
        }
        sheet.set_freeze_panes(1, 0)?;
        for id in self.model.ids() {
            let c = self.model.cell(id);
            let r = (id.index() + TOP) as u32;
            let shown = match c.unit {
                Unit::Money | Unit::Shares => "#,##0;(#,##0);-",
                Unit::Percent => "0.0%",
                Unit::Multiple => "0.0\"x\"",
                Unit::PerShare => "#,##0.00",
                Unit::Days => "0.0",
                Unit::Number => "0.00",
            };
            let mut f = Format::new().set_num_format(shown);
            if c.kind == Kind::Input {
                f = f.set_font_color(Color::RGB(0x1F6F7F));
            }
            let kind = match c.kind {
                Kind::Input => "input",
                Kind::Filed => "filed",
                Kind::Formula => "formula",
            };
            sheet.write(r, 0, &c.label)?;
            sheet.write(r, 1, c.period.as_deref().unwrap_or(""))?;
            sheet.write(r, 2, kind)?;
            let v = self.model.get(s, id);
            match &c.expr {
                e if c.kind == Kind::Formula => {
                    let text = formula(e);
                    if text.len() > 8000 {
                        return Err(ExportError(format!("the formula for {} is too long for Excel", c.key)));
                    }
                    let shown = if v.is_finite() { format!("{v:?}") } else { "#N/A".into() };
                    sheet.write_with_format(r, 3, Formula::new(text).set_result(shown), &f)?;
                }
                // A blank would count as zero in Excel. A missing figure must not.
                _ if v.is_nan() => {
                    sheet.write_with_format(r, 3, Formula::new("NA()").set_result("#N/A"), &f)?;
                }
                _ => {
                    sheet.write_with_format(r, 3, v, &f)?;
                }
            }
            sheet.write(r, 4, &c.key)?;
            sheet.write(r, 5, &c.note)?;
            if let Some(x) = self.sources.get(&id).and_then(|s| s.facts.first()) {
                sheet.write(r, 6, x.accn.as_ref())?;
            }
        }
        allow_loops(&book.save_to_buffer()?)
    }
}

/// Switches on iterative calculation, which the writer has no option for.
fn allow_loops(bytes: &[u8]) -> Result<Vec<u8>, ExportError> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes))?;
    let mut out = zip::ZipWriter::new(Cursor::new(vec![]));
    let mut done = false;
    for i in 0..zip.len() {
        let mut f = zip.by_index(i)?;
        let name = f.name().to_string();
        let mut data = vec![];
        f.read_to_end(&mut data)?;
        if name == "xl/workbook.xml" {
            let text = String::from_utf8_lossy(&data);
            let new = text.replacen("<calcPr ", "<calcPr iterate=\"1\" iterateCount=\"1000\" iterateDelta=\"1E-9\" ", 1);
            done = new != text;
            data = new.into_bytes();
        }
        out.start_file(name, zip::write::SimpleFileOptions::default())?;
        out.write_all(&data)?;
    }
    if !done {
        return Err(ExportError("the workbook has no calculation settings to change".into()));
    }
    Ok(out.finish()?.into_inner())
}
