//! The first tab: one page a reader can print, with the choice of case at its top, and below it
//! the way to every tab, the checks and how to use the workbook.

use std::collections::HashMap;

use rust_xlsxwriter::{
    Chart, ChartAxisLabelPosition, ChartErrorBars, ChartErrorBarsDirection, ChartErrorBarsType, ChartFormat, ChartLayout, ChartLine, ChartRange, ChartType, ConditionalFormatFormula, DataValidation, Format, FormatAlign, FormatBorder, Formula,
    ObjectMovement, Worksheet,
};
use tieout_engine::Unit;

use super::formula::{Spot, letters};
use super::place::{FIRST, HEAD, PASSES};
use super::print::{BESIDE, FIRST_WIDTH, ROW, WIDTH};
use super::{AMBER, BAND, BLUE, CHOSEN, Export, ExportError, FAIL, GREEN, GREY, INK, Ink, LIGHT, Look, Marks, PALE, PASS, RULE, Text, color, dress, live, plain, quiet, said, shown, strong};
use crate::checks::{Area, Outcome};
use crate::layout::{SheetId, Style};

/// Column of the first case beside the choice, and of the charts.
const SIDE: u16 = 3;
const FIELD: u16 = 4;
/// Columns of what a deal is paid for with, what it pays for and what comes of it: the words, then the figure.
const PARTS: [(u16, u16); 3] = [(0, 1), (3, 6), (8, 11)];
/// Column where the figures behind the chart of methods begin. They are not printed.
const BEHIND: u16 = BESIDE + 1;

/// A figure as a formula and what it gives.
type Figure = (String, f64);

/// One bar of the chart of methods.
struct Method {
    label: String,
    low: Option<Figure>,
    middle: Option<Figure>,
    high: Option<Figure>,
    /// Only shows cells of the Range tab, so it is a link.
    link: bool,
}

/// Part of a deal: its heading, and its lines by key.
type Part = (&'static str, &'static [&'static str]);

const BUYOUT: [Part; 3] = [
    ("Buyout: paid with", &["NewDebt", "CashFromBalance", "RolledEquity", "SponsorEquity", "SourcesTotal"]),
    ("Paid for", &["OfferEquity", "Refinanced", "FinancingFees", "IssueDiscount", "AdvicePaid", "UsesTotal"]),
    ("What comes of it", &["OfferPrice", "EntryMultiple", "SponsorIrr", "SponsorMultiple", "TargetIrr", "MaxPrice"]),
];
const MERGER: [Part; 3] = [
    ("Merger: paid with", &["StockPaid", "CashPaid", "MergerDebt", "DebtTaken", "DealSources"]),
    ("Paid for", &["DealEquity", "DealFees", "DebtTaken", "DealUses"]),
    ("What comes of it", &["DealPrice", "DealMultiple", "ExchangeRatio", "TargetHolders", "Accretion"]),
];

impl Export<'_> {
    pub(super) fn summary(&mut self, w: &mut Worksheet) -> Result<(), ExportError> {
        let m = self.m;
        let bank = m.is_bank();
        self.title(w, &m.name, &format!("{} · valued at {} · built from its filings to {} ({})", m.ticker, m.price_date.format("%-d %b %Y"), m.balance.1.format("%-d %b %Y"), m.balance.0))?;
        w.set_column_width(0, FIRST_WIDTH)?;
        w.set_column_range_width(1, BESIDE, WIDTH)?;
        self.papers[0].holds(0, BESIDE - 1);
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
        let Some(plan) = m.sheets.iter().find(|s| s.id == SheetId::Forecast) else { return Ok(()) };
        self.selector(w)?;

        let mut at = CHOSEN.row + 3;
        let key_figures = at;
        w.write_with_format(at, 0, "Value per share", &strong().set_font_size(14))?;
        let v = m.keys.value;
        w.write_with_format(at, 1, live(self.cell(0, v), self.get(v)), &strong().set_font_size(18).set_font_color(color(AMBER)).set_num_format("$#,##0.00"))?;
        w.set_row_height(at, 28)?;
        self.papers[0].heights.insert(at, 28.0);
        for key in ["Price", "Upside", "ExitValue", "EnterpriseValue", "EquityValue", if bank { "EquityRate" } else { "Wacc" }, "TerminalGrowth", "TerminalShare"] {
            let Some(c) = self.find(key) else { continue };
            at += 1;
            w.write_with_format(at, 0, m.model.cell(c).label.as_str(), &plain().set_indent(1))?;
            self.link(w, Spot { sheet: 0, row: at, col: 1 }, c, Style::Line, false)?;
        }
        let beside = at;

        at = self.field(w, at + 2)?;
        for (id, parts) in [(SheetId::Buyout, BUYOUT), (SheetId::Merger, MERGER)] {
            if self.page_of(id).is_some() && self.find(parts[0].1[0]).is_some() {
                at = self.deal(w, at + 2, &parts)?;
            }
        }

        // The years, as links.
        at += 2;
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
        // Where the forecast tab shows them, or else where they are worked out, so that every year of a line comes from one row there.
        let forecast = self.page_of(SheetId::Forecast).expect("there is a plan") + FIRST;
        let mut row_of = HashMap::new();
        for &(key, style) in lines {
            let cells: Vec<_> = plan.columns.iter().map(|c| self.find(&format!("{key}.{c}"))).collect();
            let Some(&c) = cells.iter().rev().flatten().next() else { continue };
            at += 1;
            row_of.insert(key, at);
            w.write_with_format(at, 0, m.model.cell(c).label.as_str(), &match style {
                Style::Total => strong(),
                Style::Ratio => plain().set_italic().set_indent(1),
                _ => plain().set_indent(1),
            })?;
            for (j, c) in cells.iter().enumerate() {
                if let Some(c) = c {
                    let from = self.places.shown.get(&(forecast, *c)).unwrap_or(&self.places.home[c]);
                    let text = Text { text: format!("{}!{}", self.names[from.sheet], from.cell()), link: true, odd: false };
                    self.put(w, Spot { sheet: 0, row: at, col: j as u16 + 1 }, *c, style, j >= plan.actual, Some(&text), Marks { dollar: key == "Revenue", ..Marks::default() })?;
                }
            }
        }
        // Some cases have no answer, such as a price at which a weak company earns the return. That is no fault, so it is said quietly.
        let none = ConditionalFormatFormula::new().set_rule(format!("ISNA(B{})", key_figures + 1).as_str()).set_format(Format::new().set_font_color(color(GREY)));
        w.add_conditional_format(key_figures, 1, at, BESIDE - 1, &none)?;
        let (second, line) = if bank { ("CommonIncome", "ReturnOnEquity") } else { ("OperatingIncome", "OperatingMargin") };
        if let (Some(&a), Some(&b)) = (row_of.get("Revenue"), row_of.get(second)) {
            let words = if bank { ("Profit for common shares", "Return on equity") } else { ("Operating income", "Operating margin") };
            let mut chart = self.chart("Summary", (years, 1, plan.columns.len() as u16), &[(a, "Revenue", 0xD8D2C6), (b, words.0, AMBER)], row_of.get(line).map(|&r| (r, words.1)), "Reported, then forecast. US$ millions", false);
            let high: f64 = (key_figures..=beside).map(|r| if r == key_figures { 28.0 } else { ROW }).sum();
            chart.set_width(across(SIDE)).set_height((high / 0.75) as u32);
            w.insert_chart(key_figures, SIDE, &chart)?;
        }

        // The second page.
        at += 2;
        self.papers[0].table(at);
        self.papers[0].forced.push(at);
        w.write_with_format(at, 0, "Tabs", &heading)?;
        for (i, words) in (1..self.names.len()).zip(self.contents()) {
            at += 1;
            self.go(w, at, 0, i, Spot { sheet: i, row: 0, col: 0 }, self.names[i])?;
            w.write_with_format(at, 1, words, &quiet())?;
        }

        let tests = self.tests();
        let mut told = vec![];
        for area in Area::ALL {
            at += 2;
            self.papers[0].table(at);
            w.write_with_format(at, 0, area.title(), &heading)?;
            let head = quiet().set_align(FormatAlign::Right);
            let heads: &[&str] = match area {
                Area::Arithmetic => &["Limit"],
                Area::Filings => &["Needed", "Found"],
                Area::Plausible => &["Limit", "Worst", "First in"],
            };
            for (col, name) in (2..).zip(heads) {
                w.write_with_format(at, col, *name, &head)?;
            }
            let first = at + 1;
            let mut looks = 0;
            for t in tests.iter().filter(|t| t.area == area) {
                at += 1;
                looks += usize::from(t.outcome == Outcome::Look);
                w.write_with_format(at, 0, t.label.as_str(), &plain().set_indent(1))?;
                let room = format!("C{}", at + 1);
                w.write_with_format(at, 1, Formula::new(t.text.replace("ROOM", &room)).set_result(shown(t.outcome)), &strong().set_align(FormatAlign::Right))?;
                if let Some(x) = t.room {
                    w.write_with_format(at, 2, x, &quiet().set_num_format("General"))?;
                }
                if let Some((text, x, unit)) = &t.worst {
                    w.write_with_format(at, 3, live(text.clone(), *x), &quiet().set_num_format(if area == Area::Filings { "0_)" } else { self.number(*unit) }))?;
                }
                if let Some((text, year)) = &t.first {
                    let text = text.replace("{}", &(at + 1).to_string());
                    // Each reads another table, so none is the formula beside it.
                    let f = quiet().set_align(FormatAlign::Right).set_border_left(FormatBorder::Dotted).set_border_left_color(color(AMBER));
                    w.write_with_format(at, 4, Formula::new(text).set_result(year.as_str()), &f)?;
                }
                if !t.words.is_empty() {
                    w.write_with_format(at, 3, t.words.as_str(), &quiet())?;
                }
            }
            if area == Area::Filings {
                continue;
            }
            at += 1;
            let bad = format!("COUNTIF(B{}:B{at},\"LOOK\")", first + 1);
            let total = strong().set_align(FormatAlign::Right).set_border_top(FormatBorder::Thin);
            if area == Area::Arithmetic {
                w.write_with_format(at, 0, "Together, as every tab shows it", &strong())?;
                w.write_with_format(at, 1, Formula::new(format!("IF({bad}=0,\"{PASS}\",\"{FAIL}\")")).set_result(if looks == 0 { PASS } else { FAIL }), &total)?;
            } else {
                w.write_with_format(at, 0, "Questions, as every tab counts them", &strong())?;
                w.write_with_format(at, 1, live(bad, looks as f64), &total.set_num_format("0_)"))?;
            }
            told.push((Spot { sheet: 0, row: at, col: 1 }, looks));
        }
        self.verdict = [told[0], told[1]];
        self.status(w, 0)?;

        at += 2;
        self.papers[0].table(at);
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
        w.write_with_format(at, 0, "The number at the top of this tab chooses the case every tab shows. The Cases tab holds what each assumes, and compares them.", &plain().set_indent(1))?;
        at += 1;
        w.write_with_format(at, 0, "Money and shares are in millions on every tab, so type 5 billion as 5,000.", &plain().set_indent(1))?;
        if !self.places.groups.is_empty() {
            at += 1;
            w.write_with_format(at, 0, format!("Interest depends on cash and cash on interest. The Interest tab works through that {PASSES} times, so Excel needs no special setting."), &plain().set_indent(1))?;
        }
        if !m.warnings.is_empty() {
            at += 2;
            self.papers[0].table(at);
            w.write_with_format(at, 0, "Know before trusting it", &heading)?;
            for note in &m.warnings {
                at += 1;
                w.merge_range(at, 0, at, 9, note, &plain().set_text_wrap().set_align(FormatAlign::Top).set_indent(1))?;
                let high = 13.5 * (note.chars().count() / 135 + 1) as f64;
                w.set_row_height(at, high)?;
                self.papers[0].heights.insert(at, high);
            }
        }
        at += 2;
        w.write_with_format(at, 0, "A model, not advice. The arithmetic is checked; whether the forecast comes true is not something it can know.", &quiet())?;
        self.papers[0].holds(at, 0);
        w.set_freeze_panes(CHOSEN.row + 2, 0)?;
        Ok(())
    }

    /// The cell that chooses the case, and beside it every case with its value per share.
    fn selector(&mut self, w: &mut Worksheet) -> Result<(), ExportError> {
        let Spot { row, col, .. } = CHOSEN;
        let n = self.cases.len();
        w.write_with_format(row, 0, "Case to show, by its number", &strong())?;
        let f = self.look(Look { unit: Unit::Switch, ink: Ink::Assumption, style: Style::Line, forecast: false, odd: false, dollar: false });
        w.write_with_format(row, col, (self.live + 1) as f64, &f.set_num_format("0_)").set_bold())?;
        let all: Vec<String> = (1..=n).map(|i| i.to_string()).collect();
        let rule = DataValidation::new().allow_list_strings(&all)?.set_error_title("Choose a case by its number")?.set_error_message("The numbers stand beside this cell, each before the name of its case.")?;
        w.add_data_validation(row, col, row, col, &rule)?;
        w.write_with_format(row + 1, 0, "Value per share in each case", &plain().set_indent(1))?;
        // A page has room for ten.
        let room = usize::from(BESIDE - SIDE);
        for (i, case) in self.cases.iter().enumerate().take(room) {
            let at = SIDE + i as u16;
            let [name, value] = self.case_at(i, self.m.keys.value);
            let tab = self.names[name.sheet];
            let text = format!("\"{}  \"&{tab}!{}", i + 1, name.cell());
            w.write_with_format(row, at, Formula::new(text).set_result(format!("{}  {}", i + 1, case.name)), &quiet().set_align(FormatAlign::Right))?;
            let f = self.look(Look { unit: Unit::PerShare, ink: Ink::Link, style: Style::Line, forecast: false, odd: false, dollar: false });
            w.write_with_format(row + 1, at, live(format!("{tab}!{}", value.cell()), self.m.model.get(&case.state, self.m.keys.value)), &f)?;
        }
        let on = ConditionalFormatFormula::new()
            .set_rule(format!("COLUMN()-{SIDE}=${}${}", letters(col), row + 1).as_str())
            .set_format(Format::new().set_bold().set_font_color(color(AMBER)).set_background_color(color(BAND)));
        w.add_conditional_format(row, SIDE, row + 1, SIDE + n.min(room) as u16 - 1, &on)?;
        Ok(())
    }

    /// Every method that gives a value per share, in the order they are drawn.
    fn methods(&self) -> Vec<Method> {
        if let Some(i) = self.page_of(SheetId::Range) {
            let known = self.m.ranges(self.s);
            let tab = self.names[i + FIRST];
            let at = |col: char, row: u32, x: f64| Some((format!("{tab}!{col}{}", row + 1), x));
            return self.places.pages[i]
                .rows
                .iter()
                .filter_map(|r| Some((r, known.iter().find(|k| k.label == r.label)?)))
                .map(|(r, k)| Method { label: r.label.clone(), low: at('B', r.row, k.low), middle: r.cells.iter().find(|c| c.0 == 2).and_then(|_| at('C', r.row, k.mid)), high: at('D', r.row, k.high), link: true })
                .collect();
        }
        // A bank has no peers and no deals, so its methods are its tables and the past year.
        let ends = |title: &str, at: [(usize, usize); 2]| {
            let [(a, x), (b, y)] = at.map(|(row, col)| self.far(title, row, col)).into_iter().collect::<Option<Vec<_>>>()?.try_into().ok()?;
            let known = !x.is_nan() && !y.is_nan();
            Some([(format!("MIN({a},{b})"), if known { x.min(y) } else { f64::NAN }), (format!("MAX({a},{b})"), if known { x.max(y) } else { f64::NAN })])
        };
        let one = |key: &str| self.find(key).map(|c| (self.cell(0, c), self.get(c)));
        [("Excess returns", "Value per share: ", [(3, 1), (1, 3)], "ValuePerShare"), ("The same, sold at a multiple", "Value per share if sold", [(2, 1), (2, 3)], "ExitValue")]
            .into_iter()
            .filter_map(|(label, title, at, key)| {
                let [low, high] = ends(title, at)?;
                Some(Method { label: label.into(), low: Some(low), middle: one(key), high: Some(high), link: false })
            })
            .chain(one("YearLow").zip(one("YearHigh")).map(|(low, high)| Method { label: "Past year of closing prices".into(), low: Some(low), middle: None, high: Some(high), link: true }))
            .collect()
    }

    /// Every method against today's price: the figures, and beside each its bar. Returns the last row it takes.
    ///
    /// Each bar is drawn from a point, so that the price can stand among them as a line on the same
    /// scale. Two kinds of chart in one frame would each have a scale of its own.
    fn field(&mut self, w: &mut Worksheet, top: u32) -> Result<u32, ExportError> {
        let (all, Some(price)) = (self.methods(), self.find("Price")) else { return Ok(top) };
        if all.is_empty() {
            return Ok(top - 2);
        }
        let n = all.len() as u32;
        let (cell, now) = (self.cell(0, price), self.get(price));
        let title = Formula::new(format!("\"What a share is worth, by method. The line is today's price, $\"&TEXT({cell},\"#,##0.00\")")).set_result(format!("What a share is worth, by method. The line is today's price, ${now:.2}"));
        w.write_with_format(top, 0, title, &strong().set_font_color(color(AMBER)))?;
        let head = top + 1;
        self.head(w, head, "", &[(1, "Low".into(), false), (2, "Middle".into(), false), (3, "High".into(), false)], false)?;
        let helper = quiet().set_num_format(self.number(Unit::PerShare));
        let under = quiet().set_align(FormatAlign::Right).set_border_bottom(FormatBorder::Thin).set_border_color(color(INK));
        w.write_with_format(top, BEHIND, "What the chart draws", &quiet())?;
        for (col, name) in (BEHIND..).zip(["From", "To", "Middle", "Low part", "High part", "Height"]) {
            w.write_with_format(head, col, name, &under)?;
        }
        let first = head + 1;
        let anchor = {
            let home = self.places.home[&price];
            format!("{}!{}", self.names[home.sheet], home.fixed())
        };
        let [from, to, middle] = [0, 1, 2].map(|i| letters(BEHIND + i));
        for (row, method) in (first..).zip(&all) {
            w.write_with_format(row, 0, method.label.as_str(), &plain().set_indent(1))?;
            let x = |f: &Option<Figure>| f.as_ref().map_or(f64::NAN, |f| f.1);
            for (col, figure) in (1..).zip([&method.low, &method.middle, &method.high]) {
                let Some((text, v)) = figure else { continue };
                // The middle is a link even where the ends are worked out here.
                let link = method.link || col == 2;
                let f = self.look(Look { unit: Unit::PerShare, ink: if link { Ink::Link } else { Ink::Formula }, style: Style::Line, forecast: false, odd: !link, dollar: false });
                w.write_with_format(row, col, live(text.clone(), *v), &f)?;
            }
            // Without both ends there is no bar: it starts at the price and is of no length.
            let k = row + 1;
            let (l, m, h) = (x(&method.low), x(&method.middle), x(&method.high));
            let known = !(l + h).is_nan();
            let (a, b) = if known { (l, h) } else { (now, now) };
            let c = if m.is_nan() { b } else { m };
            for (col, (text, v)) in (BEHIND..).zip([
                (format!("IF(ISNUMBER(B{k}+D{k}),B{k},{anchor})"), a),
                (format!("IF(ISNUMBER(B{k}+D{k}),D{k},{anchor})"), b),
                (format!("IF(ISNUMBER(C{k}),C{k},{to}{k})"), c),
                (format!("IF(ISNUMBER(B{k}+D{k}),{middle}{k}-{from}{k},0)"), if known { c - a } else { 0.0 }),
                (format!("IF(ISNUMBER(B{k}+D{k}),{to}{k}-{middle}{k},0)"), if known { b - c } else { 0.0 }),
            ]) {
                w.write_with_format(row, col, live(text, v), &helper)?;
            }
            w.write_with_format(row, BEHIND + 5, f64::from(first + n - row) - 0.5, &quiet().set_num_format("0.0"))?;
        }
        // The line of the price, from bottom to top.
        let line = first + n;
        for (row, height) in [(line, 0.0), (line + 1, f64::from(n))] {
            w.write_with_format(row, BEHIND, live(anchor.clone(), now), &helper)?;
            w.write_with_format(row, BEHIND + 5, height, &quiet().set_num_format("0.0"))?;
        }

        let name = self.names[0];
        let range = |col: u16| (name, first, col, line - 1, col);
        let mut chart = Chart::new(ChartType::ScatterStraight);
        for (start, length, fill) in [(BEHIND, BEHIND + 3, LIGHT), (BEHIND + 2, BEHIND + 4, AMBER)] {
            let mut bar = ChartErrorBars::new();
            bar.set_type(ChartErrorBarsType::Custom(ChartRange::new_from_range(name, first, length, line - 1, length), ChartRange::new_from_range(name, first, length, line - 1, length)))
                .set_direction(ChartErrorBarsDirection::Plus)
                .set_end_cap(false)
                .set_format(ChartFormat::new().set_line(ChartLine::new().set_color(color(fill)).set_width(9.0)));
            chart.add_series().set_categories(range(start)).set_values(range(BEHIND + 5)).set_format(ChartFormat::new().set_no_line()).set_x_error_bars(&bar);
        }
        // A scale makes room for points but not for what is drawn from them, so the far ends are points too, unseen.
        chart.add_series().set_categories(range(BEHIND + 1)).set_values(range(BEHIND + 5)).set_format(ChartFormat::new().set_no_line());
        chart
            .add_series()
            .set_categories((name, line, BEHIND, line + 1, BEHIND))
            .set_values((name, line, BEHIND + 5, line + 1, BEHIND + 5))
            .set_format(ChartFormat::new().set_line(ChartLine::new().set_color(color(INK)).set_width(1.5)));
        dress(&mut chart);
        chart.title().set_hidden();
        chart.legend().set_hidden();
        chart.y_axis().set_min(0).set_max(n).set_hidden(true).set_major_gridlines(false);
        chart.x_axis().set_num_format("$#,##0").set_label_position(ChartAxisLabelPosition::Low).set_major_gridlines(true).set_major_gridlines_line(&ChartLine::new().set_color(color(RULE)).set_width(0.5));
        // Each bar is level with its line of the table: a row above, and one below for the scale.
        let rows = f64::from(n + 2);
        chart.plot_area().set_layout(&ChartLayout::new().set_offset(0.02, 1.0 / rows).set_dimensions(0.95, f64::from(n) / rows));
        chart.set_width(across(FIELD)).set_height((rows * ROW / 0.75) as u32);
        chart.set_object_movement(ObjectMovement::MoveAndSizeWithCells);
        chart.set_alt_text("The range of values per share each method gives, and today's price");
        w.insert_chart(head, FIELD, &chart)?;
        Ok(line)
    }

    /// Sources, uses and results of a deal side by side. Returns the last row it takes.
    fn deal(&mut self, w: &mut Worksheet, top: u32, parts: &[Part; 3]) -> Result<u32, ExportError> {
        let mut end = top;
        for (&(title, keys), (col, figure)) in parts.iter().zip(PARTS) {
            let edge = strong().set_font_color(color(AMBER)).set_border_bottom(FormatBorder::Thin).set_border_color(color(INK));
            for c in col..=figure {
                w.write_blank(top, c, &edge)?;
            }
            w.write_with_format(top, col, title, &edge)?;
            let mut row = top;
            for key in keys {
                // The change in earnings is by year: the first.
                let by_year = || self.m.model.ids().find(|&c| self.m.model.cell(c).key.strip_prefix(key).is_some_and(|k| k.starts_with('.')));
                let Some(c) = self.find(key).or_else(by_year) else { continue };
                row += 1;
                let cell = self.m.model.cell(c);
                let total = key.ends_with("Total") || matches!(*key, "DealSources" | "DealUses");
                let label = cell.period.as_ref().map_or(cell.label.clone(), |p| format!("{}, {p}", cell.label));
                w.write_with_format(row, col, label, &if total { strong() } else { plain().set_indent(1) })?;
                let text = Text { text: self.cell(0, c), link: true, odd: false };
                let marks = Marks { dollar: row == top + 1, ..Marks::default() };
                self.put(w, Spot { sheet: 0, row, col: figure }, c, if total { Style::Total } else { Style::Line }, false, Some(&text), marks)?;
            }
            end = end.max(row);
        }
        Ok(end)
    }
}

/// Pixels from the left edge of a column to the right edge of what is printed.
fn across(from: u16) -> u32 {
    u32::from(BESIDE - from) * (WIDTH * 7.0 + 5.0) as u32
}
