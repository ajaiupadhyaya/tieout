//! Drawing. One loud figure per screen; everything around it is a quiet grid.

use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use tieout_data::{TieKind, TieStatus};
use tieout_engine::{CellId, Kind, Unit};
use tieout_models::{Answer, Down, Grid, Row, Sheet, SheetId, Style as RowStyle};

use crate::app::{App, Cursor, Hit, Message, Mode, SHEETS, place};
use crate::desk::{Desk, GRID_GROWTH, GRID_RATES};
use crate::theme::Theme;
use crate::{deals, depth, digits, format, words};

pub const MIN: (u16, u16) = (100, 30);

pub(crate) struct Pen<'a> {
    pub buf: &'a mut Buffer,
    pub t: Theme,
}

impl Pen<'_> {
    /// Text from the left, cut with an ellipsis if it does not fit.
    pub fn put(&mut self, x: u16, y: u16, w: u16, s: &str, style: Style) {
        let a = self.buf.area;
        if y < a.y || y >= a.bottom() || x < a.x || x >= a.right() || w == 0 {
            return;
        }
        let w = w.min(a.right() - x) as usize;
        if s.chars().count() > w {
            let cut: String = s.chars().take(w - 1).chain(['…']).collect();
            self.buf.set_stringn(x, y, cut, w, style);
        } else {
            self.buf.set_stringn(x, y, s, w, style);
        }
    }
    /// Text against the right edge of a column. Figures that do not fit become `#`,
    /// because a shortened figure would be a wrong one.
    pub fn right(&mut self, x: u16, y: u16, w: u16, s: &str, style: Style) {
        let n = s.chars().count() as u16;
        if n > w {
            self.put(x, y, w, &"#".repeat(w as usize), style);
        } else {
            self.put(x + w - n, y, n, s, style);
        }
    }
    pub fn fill(&mut self, r: Rect, style: Style) {
        for y in r.top()..r.bottom() {
            for x in r.left()..r.right() {
                if let Some(c) = self.buf.cell_mut((x, y)) {
                    c.reset();
                    c.set_style(style);
                }
            }
        }
    }
    pub fn rule(&mut self, x: u16, y: u16, w: u16) {
        let s = self.t.rule();
        self.put(x, y, w, &"─".repeat(w as usize), s);
    }
    pub fn heading(&mut self, x: u16, y: u16, w: u16, s: &str) {
        let style = self.t.accent().add_modifier(Modifier::BOLD);
        self.put(x, y, w, &s.to_uppercase(), style);
    }
    /// A framed panel over the screen. Returns the space inside.
    fn panel(&mut self, r: Rect, title: &str) -> Rect {
        let t = self.t;
        self.fill(r, t.text());
        self.rule(r.x + 1, r.y, r.width.saturating_sub(2));
        self.rule(r.x + 1, r.bottom() - 1, r.width.saturating_sub(2));
        for y in r.y + 1..r.bottom() - 1 {
            self.put(r.x, y, 1, "│", t.rule());
            self.put(r.right() - 1, y, 1, "│", t.rule());
        }
        for (x, y, c) in [(r.x, r.y, "┌"), (r.right() - 1, r.y, "┐"), (r.x, r.bottom() - 1, "└"), (r.right() - 1, r.bottom() - 1, "┘")] {
            self.put(x, y, 1, c, t.rule());
        }
        self.put(r.x + 2, r.y, r.width - 4, &format!(" {} ", title.to_uppercase()), t.accent().add_modifier(Modifier::BOLD));
        Rect { x: r.x + 3, y: r.y + 2, width: r.width - 6, height: r.height - 3 }
    }
}

fn middle(area: Rect, w: u16, h: u16) -> Rect {
    let (w, h) = (w.min(area.width), h.min(area.height));
    Rect { x: area.x + (area.width - w) / 2, y: area.y + (area.height - h) / 2, width: w, height: h }
}

pub fn draw(app: &mut App, f: &mut Frame) {
    let area = f.area();
    app.hits.clear();
    let mut p = Pen { buf: f.buffer_mut(), t: app.settings.theme };
    let text = p.t.text();
    p.fill(area, text);
    app.hidden = area.width < MIN.0 || area.height < MIN.1;
    if app.hidden {
        let lines = [format!("Tieout needs a window of at least {} × {}.", MIN.0, MIN.1), format!("This one is {} × {}. Make it larger, or press q to quit.", area.width, area.height)];
        for (i, l) in lines.iter().enumerate() {
            p.put(area.x + 1, area.y + i as u16, area.width.saturating_sub(1), l, text);
        }
        return;
    }
    let body = Rect { x: area.x + 1, y: area.y + 2, width: area.width - 2, height: area.height - 5 };
    if app.desk.is_none() {
        opening(app, &mut p, area);
    } else {
        header(app, &mut p, area);
        let hits = match app.sheet {
            SheetId::Value => value(app, &mut p, body),
            SheetId::Capital => capital(app, &mut p, body),
            SheetId::Filings | SheetId::Forecast | SheetId::Stub => table(app, &mut p, body),
            SheetId::Peers => deals::peers(app, &mut p, body),
            SheetId::Buyout => deals::buyout(app, &mut p, body),
            SheetId::Merger => deals::merger(app, &mut p, body),
            SheetId::Range => deals::range(app, &mut p, body),
            SheetId::Credit => depth::credit(app, &mut p, body),
            SheetId::Risk => depth::risk(app, &mut p, body),
            SheetId::Options => depth::options(app, &mut p, body),
            SheetId::Hindcast => depth::hindcast(app, &mut p, body),
        };
        app.hits.extend(hits);
        status(app, &mut p, Rect { y: area.bottom() - 3, height: 1, ..body });
        p.rule(area.x, area.bottom() - 2, area.width);
        footer(app, &mut p, Rect { y: area.bottom() - 1, height: 1, ..body });
    }
    match &app.mode {
        Mode::Trace(path) => trace(app, &mut p, area, path),
        Mode::Help => help(app, &mut p, area),
        Mode::Notes => notes(app, &mut p, area),
        Mode::Compare => compare(app, &mut p, area),
        Mode::Grids(all, at) => grids(app, &mut p, area, all, *at),
        Mode::Command(t, i) => command(app, &mut p, area, t, *i),
        Mode::Pick(t, i) => pick(app, &mut p, area, t, *i),
        Mode::Contact(t, q) => contact(app, &mut p, area, t, q),
        _ => {}
    }
}

fn dated(d: chrono::NaiveDate) -> String {
    d.format("%-d %b %Y").to_string()
}

fn header(app: &App, p: &mut Pen, area: Rect) {
    let d = app.desk.as_ref().unwrap();
    let (b, t) = (d.book(), p.t);
    let y = area.y;
    let ticker = format!(" {} ", b.ticker);
    let n = ticker.chars().count() as u16;
    p.put(area.x + 1, y, n, &ticker, t.cursor());
    let s = &d.statements;
    let year = s.last_annual();
    let tied = s.is_tied(year);
    let mapped = s.mapped(year).map_or(String::new(), |m| format!(" · {:.0}% mapped", m * 100.0));
    let newest = match s.year_to_date() {
        Some(c) => format!("{} 10-K + 10-Q to {}", b.last_actual, dated(s.column(c).end)),
        None => format!("{} 10-K, year to {}", b.last_actual, dated(s.column(year).end)),
    };
    let facts = format!("{newest} · {}{mapped} ", if tied { "tied ✓" } else { "not tied ✗" });
    let w = facts.chars().count() as u16;
    let x = area.right().saturating_sub(w + 1);
    p.put(x, y, w, &facts, if tied { t.quiet() } else { t.bad() });
    // What a reader should know before trusting the figures is announced on every screen.
    let mut end = x.saturating_sub(2);
    if !b.warnings.is_empty() {
        let k = b.warnings.len();
        let s = format!("{k} {}: i", if k == 1 { "note" } else { "notes" });
        let w = s.chars().count() as u16;
        end = end.saturating_sub(w + 2);
        let at = (area.x + n + 4 + b.name.chars().count() as u16).min(end + 2);
        p.put(at, y, w, &s, t.accent().add_modifier(Modifier::BOLD));
    }
    p.put(area.x + n + 2, y, end.saturating_sub(area.x + n + 2), &b.name, t.strong());
    p.rule(area.x, y + 1, area.width);
}

fn footer(app: &mut App, p: &mut Pen, r: Rect) {
    let t = p.t;
    let mut x = r.x;
    let sheets: Vec<_> = app.desk.as_ref().unwrap().book().sheets.iter().map(|s| (s.id, s.title)).collect();
    // Every key stays in sight. When there is no room for all the names, the ones furthest
    // from the open screen go first.
    let here = sheets.iter().position(|s| s.0 == app.sheet).unwrap_or(0);
    let mut named = vec![true; sheets.len()];
    let long = |named: &[bool]| sheets.iter().zip(named).map(|(s, n)| if *n { s.1.len() + 4 } else { 3 }).sum::<usize>();
    // A wide window keeps room for the keys used most; a narrow one leaves them to the help.
    let spare = if r.width >= 130 { 46 } else { 8 };
    while long(&named) + spare > r.width as usize {
        let Some(far) = (0..sheets.len()).filter(|&i| named[i] && i != here).max_by_key(|&i| i.abs_diff(here)) else { break };
        named[far] = false;
    }
    for ((id, title), named) in sheets.into_iter().zip(named) {
        let key = SHEETS[place(id)].1;
        let s = if named { format!("{key} {title}") } else { key.to_string() };
        let w = s.chars().count() as u16;
        let style = if id == app.sheet { t.accent().add_modifier(Modifier::BOLD | Modifier::UNDERLINED) } else { t.quiet() };
        p.put(x, r.y, w, &s, style);
        app.hits.push((Rect { x, y: r.y, width: w, height: 1 }, Hit::Screen(id)));
        x += w + 2;
    }
    // Least needed first: these are dropped until the rest fit.
    let mut keys = match app.sheet {
        SheetId::Filings => vec!["↑↓←→ move", "i notes", "⏎ trace", "/ go", "? help"],
        SheetId::Forecast | SheetId::Stub => vec!["u undo", "c case", "f fill", "- + nudge", "e type", "⏎ trace", "/ go", "? help"],
        SheetId::Peers => vec!["←→ move", "/ go", "⏎ trace", "d drop", "a add", "? help"],
        SheetId::Merger => vec!["- + nudge", "g tables", "/ go", "⏎ trace", "e type", "a target", "? help"],
        SheetId::Buyout => vec!["c case", "- + nudge", "g tables", "/ go", "⏎ trace", "e type", "? help"],
        SheetId::Hindcast => vec!["/ go", "←→ report", "? help"],
        SheetId::Range => vec!["↑↓ move", "c case", "⏎ trace", "/ go", "? help"],
        _ => vec!["u undo", "c case", "←→ nudge", "e type", "⏎ trace", "/ go", "? help"],
    };
    let room = r.right().saturating_sub(x) as usize;
    while keys.join("   ").chars().count() > room && keys.len() > 1 {
        keys.remove(0);
    }
    p.right(x, r.y, room as u16, &keys.join("   "), t.quiet());
}

/// The line that says what the cursor is on, or what just happened.
fn status(app: &App, p: &mut Pen, r: Rect) {
    let t = p.t;
    match (&app.mode, &app.message) {
        (Mode::Edit(text), m) => {
            let label = app.selected_label().unwrap_or_default();
            let unit = app.selected().map(|c| app.desk.as_ref().unwrap().book().model.cell(c).unit);
            let hint = match unit {
                Some(Unit::Percent) => "in percent, such as 5.5",
                Some(Unit::Money) => "in millions, or 2.5bn",
                Some(Unit::Shares) => "in millions",
                Some(Unit::Days) => "in days",
                Some(Unit::Multiple) => "a multiple, such as 12.5",
                _ => "a number",
            };
            let s = format!("{label}: {text}▏");
            let w = s.chars().count() as u16;
            p.put(r.x, r.y, r.width, &s, t.input().add_modifier(Modifier::BOLD));
            let (note, style) = match m {
                Some(Message::Error(e)) => (format!(" {e} "), t.bad()),
                _ => (format!("{hint}   ⏎ set   esc cancel"), t.quiet()),
            };
            p.put(r.x + w + 3, r.y, r.width.saturating_sub(w + 3), &note, style);
        }
        (Mode::NameCase(text), _) => {
            p.put(r.x, r.y, r.width, &format!("Name for the new case: {text}▏"), t.input().add_modifier(Modifier::BOLD));
        }
        (_, Some(Message::Error(e))) => p.put(r.x, r.y, r.width.min(e.chars().count() as u16 + 4), &format!(" ✗ {e} "), t.bad()),
        (_, Some(Message::Info(m))) => p.put(r.x, r.y, r.width, m, t.accent()),
        _ => {
            if let Some(q) = app.is_loading() {
                p.put(r.x, r.y, r.width, &format!("Opening {q}…"), t.accent());
            } else if let Some(c) = app.selected() {
                let d = app.desk.as_ref().unwrap();
                p.put(r.x, r.y, r.width, &basis(d, c), t.quiet());
            }
        }
    }
}

/// One line on where a figure comes from.
fn basis(d: &Desk, c: CellId) -> String {
    let m = &d.book().model;
    let cell = m.cell(c);
    let name = words::name(m, c, None);
    let how = match cell.kind {
        Kind::Filed => match d.book().sources.get(&c).and_then(|s| s.facts.first()) {
            Some(f) => format!("{}, filed {}, {}", f.form, dated(f.filed), cell.note),
            None => cell.note.clone(),
        },
        Kind::Input if cell.note.is_empty() => "assumption".into(),
        Kind::Input => cell.note.clone(),
        Kind::Formula if cell.note.is_empty() => words::formula(m, c).unwrap_or_default(),
        Kind::Formula => cell.note.clone(),
    };
    let changed = if d.is_changed(c) { format!(" (you changed it; it was {})", format::alone(cell.unit, m.get(&d.book().start, c))) } else { String::new() };
    format!("{name}: {how}{changed}")
}

/// The style of a figure in its place.
fn figure_style(app: &App, d: &Desk, t: Theme, c: CellId, row: RowStyle) -> Style {
    let base = match () {
        _ if d.is_input(c) => t.input(),
        _ if row == RowStyle::Total => t.strong(),
        _ if row == RowStyle::Ratio => t.quiet(),
        _ => t.text(),
    };
    let base = if d.is_changed(c) { base.add_modifier(Modifier::BOLD) } else { base };
    t.glow(base, app.heat(c))
}

/// The first of several wordings that fits in block digits, or plain bold text.
pub(crate) fn loud(p: &mut Pen, r: Rect, options: &[String], style: Style) {
    match options.iter().find(|s| digits::width(s).is_some_and(|w| w <= r.width)) {
        Some(s) => digits::draw(p.buf, r, s, style),
        None => p.put(r.x, r.y + 2, r.width, options.first().map_or("", |s| s), style.add_modifier(Modifier::BOLD)),
    }
}

/// The assumptions a figure lacks, if it lacks any.
pub(crate) fn unknown(d: &Desk, of: CellId) -> Option<String> {
    let m = d.subject.valued()?;
    let missing: Vec<_> = m.missing_for(d.state(), of).iter().map(|&c| words::name(&m.model, c, None)).collect();
    (!missing.is_empty()).then(|| format!("No source gave: {}. Type it in its row with e", missing.join(", ")))
}

/// Why there is no value, if there is none.
pub(crate) fn trouble(d: &Desk) -> Option<String> {
    let m = d.subject.valued()?;
    if d.get(m.keys.value).is_finite() {
        return None;
    }
    if let Some(s) = unknown(d, m.keys.value) {
        return Some(s);
    }
    if d.get(m.keys.terminal_growth) >= d.get(m.keys.wacc) {
        return Some(format!("Terminal growth must stay below the cost of {}", if m.is_bank() { "equity" } else { "capital" }));
    }
    if !d.book().model.loop_errors(d.state()).is_empty() {
        return Some("Interest and cash do not settle at these assumptions".into());
    }
    Some("One of the assumptions leads to an error. Press Enter on n/a to follow it".into())
}

// --- Value ---------------------------------------------------------------------------

fn value(app: &mut App, p: &mut Pen, r: Rect) -> Vec<(Rect, Hit)> {
    let t = p.t;
    let mut hits = vec![];
    let wide = r.width >= 128;
    let left = if wide { 54 } else { 44 };
    let gap = if r.height >= 33 { 1 } else { 0 };
    let heat = app.desk.as_ref().unwrap().subject.valued().map_or(0.0, |m| app.heat(m.keys.value));

    // Analysis first, because it needs the desk to itself.
    let (implied, bars, grid) = match app.desk.as_mut().unwrap().derived() {
        Some(x) => (x.implied, x.bars.clone(), x.grid.clone()),
        None => return hits,
    };
    let app = &*app;
    let d = app.desk.as_ref().unwrap();
    let m = d.subject.valued().unwrap();
    let k = &m.keys;
    let sheet = app.current().unwrap();
    let cur = app.cursor();
    let v = d.get(k.value);

    let mut y = r.y + gap;
    loud(p, Rect { x: r.x + 1, y, width: left - 3, height: 5 }, &format::price_options(v), t.glow(t.strong(), heat));
    y += 5 + gap;
    let case = &d.cases[d.active].name;
    p.put(r.x + 1, y, left - 2, &format!("value per share, {} case", case.to_lowercase()), t.strong());
    let (price, up) = (d.get(k.price), d.get(k.upside));
    match trouble(d) {
        Some(why) => {
            for (i, l) in words::fold(&why, left as usize - 4).iter().take(2).enumerate() {
                p.put(r.x + 1, y + 1 + i as u16, left - 2, &format!(" {l} "), t.bad());
            }
        }
        None => {
            let side = if up >= 0.0 { "above" } else { "below" };
            let line = format!("{} {side} {} on {}", format::alone(Unit::Percent, up.abs()), format::alone(Unit::PerShare, price), dated(m.price_date));
            p.put(r.x + 1, y + 1, left - 2, &line, t.text());
            let x = d.get(k.exit_value);
            if x.is_finite() {
                let of = if m.is_bank() { "book value" } else { "EBITDA" };
                let line = format!("{} if sold at {} {of} instead", format::alone(Unit::PerShare, x), format::alone(Unit::Multiple, d.get(k.exit_multiple)));
                p.put(r.x + 1, y + 2, left - 2, &line, t.quiet());
            }
        }
    }
    y += 3 + gap;

    // Levers on the left, the rest on the right.
    let split = sheet.rows.iter().position(|r| r.label == "Build-up").unwrap_or(sheet.rows.len());
    let check = sheet.rows.iter().position(|r| r.label == "Cross-check").unwrap_or(sheet.rows.len());
    let rows = &sheet.rows;
    y = lines(app, p, Rect { x: r.x, y, width: left, height: r.bottom() - y }, rows, 0..split, cur, &mut hits) + gap;

    if y + 2 < r.bottom() && v.is_finite() {
        p.heading(r.x + 1, y, left - 2, "Today's price asks for");
        let points = |x: f64| format::change(Unit::Percent, x).replace('%', "");
        let say = |x: Answer, what: &str| match x {
            Answer::At(x) if x.abs() < 0.0005 => format!("no change in {what}"),
            Answer::At(x) => format!("{} points of {what}, every year", points(x)),
            Answer::Outside(x) => format!("{} points of {what}: no business can", points(x)),
            Answer::None => format!("no {what} in a sensible range gets there"),
        };
        p.put(r.x + 1, y + 1, left - 2, &say(implied.growth, "growth"), t.text());
        p.put(r.x + 1, y + 2, left - 2, &format!("or {}", say(implied.margin, "margin")), t.text());
        y += 3 + gap;
    }
    let asked = m.questions(d.state());
    if !asked.is_empty() && y + 1 < r.bottom() {
        p.heading(r.x + 1, y, left - 2, "Worth a look");
        for (check, found) in asked.iter().take(3) {
            y += 1;
            let words = m.said(check, found);
            let words = if words == "no" { check.label.clone() } else { format!("{}: {words}", check.label) };
            for line in words::fold(&words, left as usize - 3).iter().take(2) {
                p.put(r.x + 1, y, left - 2, line, t.accent());
                y += 1;
            }
            y -= 1;
        }
        if asked.len() > 3 {
            y += 1;
            p.put(r.x + 1, y, left - 2, &format!("and {} more, listed in the workbook", asked.len() - 3), t.quiet());
        }
        y += 1 + gap;
    }
    if y + 1 < r.bottom() {
        p.heading(r.x + 1, y, left - 2, "Cases");
        y += 1;
        let room = (r.bottom() - y) as usize;
        // Keep the active case in view when there are many.
        let skip = (d.active + 1).saturating_sub(room);
        for (i, c) in d.cases.iter().enumerate().skip(skip).take(room) {
            let on = i == d.active;
            let style = if on { t.strong() } else { t.quiet() };
            p.put(r.x, y, 1, if on { "›" } else { " " }, t.accent());
            p.put(r.x + 2, y, left - 16, &c.name, style);
            p.right(r.x + left - 14, y, 12, &format::alone(Unit::PerShare, d.book().model.get(&c.state, k.value)), style);
            y += 1;
        }
    }

    // Right side.
    let x = r.x + left + 1;
    let w = r.right() - x;
    for y in r.y..r.bottom() {
        p.put(x - 1, y, 1, "│", t.rule());
    }
    let x = x + 1;
    let w = w - 1;
    let y = lines(app, p, Rect { x, y: r.y, width: w.min(74), height: r.height }, rows, split..check, cur, &mut hits) + gap;
    let rest = Rect { x, y, width: w, height: r.bottom().saturating_sub(y) };
    let in_check = cur.row >= check;
    let n = rows.len() - check;
    let tall = bars.len() as u16 + 1;
    if rest.height as usize >= tall as usize + n {
        tornado(p, Rect { height: tall, ..rest }, &bars, v);
        let y = rest.y + tall + gap;
        let below = Rect { x, y, width: w.min(74), height: r.bottom().saturating_sub(y) };
        if w >= GRID_WIDTH + 44 {
            let list = w - GRID_WIDTH - 2;
            lines(app, p, Rect { width: list, ..below }, rows, check..rows.len(), cur, &mut hits);
            table_of_rates(p, d, Rect { x: x + list + 2, width: GRID_WIDTH, ..below }, &grid);
        } else {
            lines(app, p, below, rows, check..rows.len(), cur, &mut hits);
        }
    } else if in_check {
        lines(app, p, Rect { width: w.min(74), ..rest }, rows, check..rows.len(), cur, &mut hits);
    } else {
        tornado(p, rest, &bars, v);
    }
    hits
}

/// Rows of single figures. Returns the row after the last one drawn.
pub(crate) fn lines(app: &App, p: &mut Pen, r: Rect, rows: &[Row], range: std::ops::Range<usize>, cur: Cursor, hits: &mut Vec<(Rect, Hit)>) -> u16 {
    let (d, t) = (app.desk.as_ref().unwrap(), p.t);
    let mut y = r.y;
    for i in range {
        if y >= r.bottom() {
            break;
        }
        let row = &rows[i];
        if row.style == RowStyle::Heading {
            p.heading(r.x + 1, y, r.width - 2, &row.label);
            y += 1;
            continue;
        }
        let Some(c) = row.cells[0] else { continue };
        let on = cur.row == i;
        let value = figure_style(app, d, t, c, row.style);
        let label = match row.style {
            RowStyle::Total => t.strong(),
            RowStyle::Ratio => t.quiet(),
            _ => t.text(),
        };
        let (label, value) = if on { (t.raised(label), t.cursor()) } else { (label, value) };
        if on {
            p.fill(Rect { x: r.x, y, width: r.width - 1, height: 1 }, t.raised(t.text()));
            p.put(r.x, y, 1, "›", t.raised(t.accent()));
        }
        let s = words::value(&d.book().model, d.state(), c);
        let mark = if d.is_changed(c) { "•" } else { " " };
        let w = s.chars().count() as u16 + 2;
        p.put(r.x + 2, y, r.width.saturating_sub(w + 3), &row.label, label);
        p.right(r.x + r.width.saturating_sub(w + 1), y, w, &format!("{mark}{s} "), value);
        hits.push((Rect { x: r.x, y, width: r.width, height: 1 }, Hit::Cell(i, 0)));
        y += 1;
    }
    y
}

/// How far a point either way on each assumption moves the value.
fn tornado(p: &mut Pen, r: Rect, bars: &[tieout_models::Bar], now: f64) {
    if r.height < 3 {
        return;
    }
    let t = p.t;
    p.heading(r.x + 1, r.y, 14, "What moves it");
    p.put(r.x + 17, r.y, r.width.saturating_sub(17), "▒ one point less   █ one point more", t.quiet());
    let label = if r.width >= 70 { 26 } else { 21 };
    let side = (r.width.saturating_sub(label + 21) / 2).min(26);
    let reach = bars.iter().flat_map(|b| [(b.up - now).abs(), (b.down - now).abs()]).filter(|x| x.is_finite()).fold(0.0, f64::max);
    if !now.is_finite() || reach <= 0.0 || side < 3 {
        p.put(r.x + 2, r.y + 1, r.width - 2, "Shown once there is a value", t.quiet());
        return;
    }
    let mid = r.x + label + 9 + side;
    for (i, b) in bars.iter().take(r.height as usize - 1).enumerate() {
        let y = r.y + 1 + i as u16;
        p.put(r.x + 2, y, label - 2, b.label.trim_end_matches(", every year"), t.text());
        p.put(mid, y, 1, "│", t.rule());
        // Both ends on one side happens when the value peaks in between: draw the longer.
        for (v, mark, style) in [(b.down, "▒", t.quiet()), (b.up, "█", t.text())] {
            if !v.is_finite() {
                continue;
            }
            let n = ((v - now).abs() / reach * side as f64).round() as u16;
            let x = if v < now { mid - n } else { mid + 1 };
            p.put(x, y, n, &mark.repeat(n as usize), style);
        }
        let (lo, hi) = if b.up < b.down { (b.up, b.down) } else { (b.down, b.up) };
        let show = |v: f64| format::alone(Unit::PerShare, v);
        // An error on either side sorts to its own end.
        let (lo, hi) = if b.up.is_nan() || b.down.is_nan() { (b.down, b.up) } else { (lo, hi) };
        p.right(r.x + label, y, 8, &show(lo), t.quiet());
        p.right(mid + side + 1, y, 9, &show(hi), t.quiet());
    }
}

const GRID_WIDTH: u16 = 36;

/// Value for changes in the discount rate and in terminal growth.
fn table_of_rates(p: &mut Pen, d: &Desk, r: Rect, grid: &[Vec<f64>]) {
    let t = p.t;
    if r.height < 7 {
        return;
    }
    let k = &d.subject.valued().unwrap().keys;
    let (wacc, g) = (d.get(k.wacc), d.get(k.terminal_growth));
    p.heading(r.x, r.y, r.width, "Discount rate × terminal growth");
    for (j, dg) in GRID_GROWTH.iter().enumerate() {
        p.right(r.x + 6 + j as u16 * 6, r.y + 1, 6, &format::alone(Unit::Percent, g + dg), t.quiet());
    }
    for (i, dr) in GRID_RATES.iter().enumerate() {
        let y = r.y + 2 + i as u16;
        p.right(r.x, y, 6, &format::alone(Unit::Percent, wacc + dr), t.quiet());
        for j in 0..GRID_GROWTH.len() {
            let v = grid[i][j];
            let s = if v.is_finite() { if v.abs() < 100.0 { format!("{v:.1}") } else { format!("{v:.0}") } } else { "n/a".into() };
            let centre = i == GRID_RATES.len() / 2 && j == GRID_GROWTH.len() / 2;
            p.right(r.x + 6 + j as u16 * 6, y, 6, &s, if centre { t.accent().add_modifier(Modifier::BOLD) } else { t.text() });
        }
    }
}

// --- Capital ---------------------------------------------------------------------------

fn capital(app: &App, p: &mut Pen, r: Rect) -> Vec<(Rect, Hit)> {
    let t = p.t;
    let d = app.desk.as_ref().unwrap();
    let Some(m) = d.subject.valued() else { return vec![] };
    let k = &m.keys;
    let (sheet, cur) = (app.current().unwrap(), app.cursor());
    let w = d.get(k.wacc);
    loud(p, Rect { x: r.x + 1, y: r.y, width: 52, height: 5 }, &[format::alone(Unit::Percent, w), "n/a".into()], t.glow(t.strong(), app.heat(k.wacc)));
    p.put(r.x + 1, r.y + 5, 44, if m.is_bank() { "cost of equity, the discount rate" } else { "cost of capital, the discount rate" }, t.strong());

    // What the rate is made of.
    let get = |key: &str| m.model.find(key).map_or(f64::NAN, |c| d.get(c));
    let (ke, kd, tax, e) = (get("CostOfEquity"), get("CostOfDebt"), get("MarginalTax"), get("EquityShare"));
    let x = r.x + 48;
    let room = r.right().saturating_sub(x);
    p.heading(x, r.y, room, "Made of");
    let parts = if m.is_bank() {
        // Shares of the rate itself, as there is only one kind of capital in it.
        let (rf, own) = (get("RiskFree"), get("Beta") * get("EquityPremium"));
        let say = |x: f64, what: String| (x / (rf + own), format!("{} {what}", format::alone(Unit::Percent, x)));
        let (a, b) = (say(rf, "without any risk".into()), say(own, format!("for a beta of {}", format::alone(Unit::Number, get("Beta")))));
        [("Treasury", a.0, a.1), ("Risk", b.0, b.1)]
    } else {
        let say = |share: f64, rate: f64| format!("{} of capital at {} adds {}", format::alone(Unit::Percent, share), format::alone(Unit::Percent, rate), format::alone(Unit::Percent, share * rate));
        [("Equity", e, say(e, ke)), ("Debt, after tax", 1.0 - e, say(1.0 - e, kd * (1.0 - tax)))]
    };
    for (i, (name, share, s)) in parts.into_iter().enumerate() {
        let y = r.y + 1 + 2 * i as u16;
        p.put(x, y, 16, name, t.text());
        p.put(x + 16, y, room.saturating_sub(16), &s, t.quiet());
        if share.is_finite() {
            let n = (share.clamp(0.0, 1.0) * room.min(50) as f64).round() as usize;
            p.put(x, y + 1, n as u16, &if i == 0 { "█" } else { "▒" }.repeat(n), if i == 0 { t.text() } else { t.quiet() });
        }
    }
    let top = r.y + 7;
    p.rule(r.x, top - 1, r.width);
    let area = Rect { x: r.x, y: top, width: 46, height: r.bottom() - top };
    // Scroll so that the cursor stays on screen.
    let rows = &sheet.rows;
    let from = scroll(cur.row, rows.len(), area.height as usize);
    let mut hits = vec![];
    lines(app, p, area, rows, from..rows.len(), cur, &mut hits);
    for (hit, h) in &hits {
        let Hit::Cell(i, _) = h else { continue };
        let Some(c) = rows[*i].cells[0] else { continue };
        let cell = m.model.cell(c);
        let note = if cell.note.is_empty() { words::formula(&m.model, c).unwrap_or_default() } else { cell.note.clone() };
        p.put(x, hit.y, room, &note, t.quiet());
    }
    hits
}

/// The first row to show so that `at` is visible and its heading if possible.
pub(crate) fn scroll(at: usize, len: usize, room: usize) -> usize {
    if len <= room { 0 } else { (at + 3).saturating_sub(room).min(len - room) }
}

// --- Filings and Forecast --------------------------------------------------------------

fn table(app: &mut App, p: &mut Pen, r: Rect) -> Vec<(Rect, Hit)> {
    let t = p.t;
    let (sheet, mut cur) = match app.current() {
        Some(s) => (s.clone(), app.cursor()),
        None => return vec![],
    };
    let Sheet { columns, rows, actual, .. } = &sheet;
    let label = if r.width >= 130 { 40 } else { 34 };
    // Wide enough for the longest figure, bracket or change mark included.
    let longest = {
        let d = app.desk.as_ref().unwrap();
        let m = &d.book().model;
        rows.iter().flat_map(|r| r.cells.iter().flatten()).map(|&c| format::grid(m.cell(c).unit, d.get(c)).trim_end_matches(')').chars().count()).max().unwrap_or(0) as u16
    };
    let cw = ((r.width - label) / columns.len().max(1) as u16).clamp(9, 12).max(longest + 2);
    let shown = ((r.width - label) / cw) as usize;
    // Bring the selected column into view, and otherwise leave the window where it was.
    cur.left = cur.left.min(columns.len().saturating_sub(shown));
    if cur.col < cur.left {
        cur.left = cur.col;
    } else if cur.col >= cur.left + shown {
        cur.left = cur.col + 1 - shown;
    }
    let extra = if app.sheet == SheetId::Filings { 2 } else { 0 };
    let top = r.y + 7 + extra;
    let room = (r.bottom() - top) as usize;
    let down = |at: usize| at.saturating_sub(1);
    if cur.row <= cur.top || cur.top + room > rows.len() + room {
        // Show the heading above the first row of a section.
        cur.top = down(cur.row);
        if cur.row <= 1 {
            cur.top = 0;
        }
    }
    if cur.row >= cur.top + room {
        cur.top = cur.row + 1 - room;
    }
    app.cursors[place(app.sheet)] = cur;
    app.page = room.saturating_sub(2).max(1);

    let mut hits = vec![];
    {
        let app = &*app;
        let d = app.desk.as_ref().unwrap();
        let at = |i: usize| r.x + label + (i - cur.left) as u16 * cw;
        let cols = cur.left..columns.len().min(cur.left + shown);

        // The loud figure.
        let loud_at = Rect { x: r.x + 1, y: r.y, width: label - 2, height: 5 };
        if app.sheet == SheetId::Filings {
            ties(d, p, r, loud_at, &columns[cur.col.min(columns.len() - 1)]);
        } else if let Some(v) = d.subject.valued() {
            let c = v.keys.value;
            loud(p, loud_at, &format::price_options(d.get(c)), t.glow(t.strong(), app.heat(c)));
            let text = format!("value per share, {} case", d.cases[d.active].name.to_lowercase());
            p.put(r.x + 1, r.y + 5, label - 2, &text, t.strong());
        }

        // The selected line as a chart, each bar above its own column.
        let row = &rows[cur.row.min(rows.len() - 1)];
        let line: Vec<f64> = cols.clone().map(|i| row.cells.get(i).copied().flatten().map_or(f64::NAN, |c| d.get(c))).collect();
        let bar = cw.saturating_sub(3);
        let chart = Rect { x: r.x + label + 2, y: r.y, width: r.width - label - 2, height: 5 };
        digits::bars(p.buf, chart, &line, bar, cw - bar, |i| {
            let i = i + cur.left;
            if i == cur.col { t.accent() } else if i < *actual { t.quiet() } else { t.input() }
        });

        // Column headings.
        let head = r.y + 5 + extra;
        for i in cols.clone() {
            let style = if i == cur.col { t.accent().add_modifier(Modifier::BOLD) } else if i < *actual { t.quiet() } else { t.strong() };
            p.right(at(i), head, cw, &columns[i], style);
        }
        p.rule(r.x, head + 1, r.width);
        if cur.left > 0 {
            p.put(at(cur.left), head, 1, "‹", t.accent());
        }
        if cols.end < columns.len() {
            p.put(r.right() - 1, head + 1, 1, "›", t.accent());
        }

        let places: Vec<_> = cols.clone().map(|i| (i, at(i), cw)).collect();
        body(app, p, Rect { y: top, height: room as u16, ..r }, rows, cur.top..rows.len(), label, &places, cur, &mut hits);
    }
    hits
}

/// Rows with a figure in each column. A row with a single figure shows it in the first.
#[allow(clippy::too_many_arguments)]
pub(crate) fn body(app: &App, p: &mut Pen, r: Rect, rows: &[Row], range: std::ops::Range<usize>, label: u16, cols: &[(usize, u16, u16)], cur: Cursor, hits: &mut Vec<(Rect, Hit)>) {
    let (d, t) = (app.desk.as_ref().unwrap(), p.t);
    let m = &d.book().model;
    for (n, i) in range.take(r.height as usize).enumerate() {
        let (row, y) = (&rows[i], r.y + n as u16);
        if row.style == RowStyle::Heading {
            p.heading(r.x + 1, y, label - 2, &row.label);
            for &(j, x, w) in cols {
                if let Some(name) = row.names.get(j) {
                    p.right(x, y, w, &format!("{} ", name.0), t.quiet());
                }
            }
            if row.names.is_empty() && row.label.chars().count() + 14 < label as usize && (n == 0 || i == 0 || row.label == "Income statement") {
                p.put(r.x + label - 13, y, 12, "US$ millions", t.quiet());
            }
            continue;
        }
        let on = i == cur.row;
        let mut style = match row.style {
            RowStyle::Total => t.strong(),
            RowStyle::Ratio => t.quiet(),
            _ => t.text(),
        };
        if on {
            p.fill(Rect { x: r.x, y, width: r.width, height: 1 }, t.raised(t.text()));
            p.put(r.x, y, 1, "›", t.raised(t.accent()));
            style = t.raised(style);
        }
        p.put(r.x + 2, y, label - 3, &row.label, style);
        hits.push((Rect { x: r.x, y, width: label, height: 1 }, Hit::Cell(i, cur.col)));
        for (n, &(j, x, w)) in cols.iter().enumerate() {
            let single = row.cells.len() == 1;
            if single && n > 0 {
                break;
            }
            hits.push((Rect { x, y, width: w, height: 1 }, Hit::Cell(i, j)));
            let here = on && (j == cur.col || single);
            // This part of the screen has fewer columns than the widest.
            if j >= row.cells.len() && !single && !here {
                continue;
            }
            let Some(c) = (if single { row.cells[0] } else { row.cells.get(j).copied().flatten() }) else {
                p.right(x, y, w, if here { " · " } else { "· " }, if here { t.cursor() } else if on { t.raised(t.rule()) } else { t.rule() });
                continue;
            };
            let mut s = figure_style(app, d, t, c, row.style);
            if on {
                s = t.raised(s);
            }
            if here {
                s = t.cursor();
            }
            let mark = if d.is_changed(c) { "•" } else { "" };
            // Brackets hang into the margin so that digits line up.
            let v = format::grid(m.cell(c).unit, d.get(c));
            let tail = if v.ends_with(')') { "" } else { " " };
            p.right(x, y, w, &format!("{mark}{v}{tail}"), s);
        }
    }
}

/// Whether the statements in one column agree with themselves.
fn ties(d: &Desk, p: &mut Pen, r: Rect, loud_at: Rect, column: &str) {
    let t = p.t;
    let s = &d.statements;
    let Some(col) = s.columns().find(|&c| s.column(c).label == column) else { return };
    let all = s.ties(col);
    let count = |x: TieStatus| all.iter().filter(|t| t.status == x).count();
    let (tied, broken) = (count(TieStatus::Tied), count(TieStatus::Broken));
    let text = format!("{tied}/{}", tied + broken);
    loud(p, loud_at, &[text], t.strong());
    let line = match (tied + broken, broken) {
        (0, _) => format!("nothing to check in {column}"),
        (_, 0) => format!("checks tie in {column}"),
        (_, 1) => format!("one check does not tie in {column}"),
        (_, n) => format!("{n} checks do not tie in {column}"),
    };
    p.put(r.x + 1, r.y + 5, loud_at.width, &line, if broken > 0 { t.bad() } else { t.strong() });
    let mut x = r.x + 1;
    for tie in &all {
        let name = match tie.kind {
            TieKind::BalanceSheet => "balance sheet",
            TieKind::CashFlow => "cash flow",
            TieKind::CashRoll => "change in cash",
            TieKind::EarningsPerShare => "earnings per share",
        };
        let gap = tie.gap.map_or(String::new(), |g| {
            use std::str::FromStr;
            let g = f64::from_str(&g.to_string()).unwrap_or(f64::NAN);
            if tie.kind == TieKind::EarningsPerShare { format!(" off by {}", format::alone(Unit::PerShare, g)) } else { format!(" off by {}", format::alone(Unit::Money, g)) }
        });
        let (mark, more, style) = match tie.status {
            TieStatus::Tied => ("✓", String::new(), t.good()),
            TieStatus::Broken => ("✗", gap, t.bad()),
            TieStatus::Untestable(_) => ("·", " not testable".into(), t.quiet()),
        };
        let s = format!("{mark} {name}{more}");
        let w = s.chars().count() as u16;
        p.put(x, r.y + 6, r.right().saturating_sub(x).min(w), &s, style);
        x += w + 3;
    }
}

// --- Panels ------------------------------------------------------------------------------

fn trace(app: &App, p: &mut Pen, area: Rect, path: &[(CellId, usize)]) {
    let d = app.desk.as_ref().unwrap();
    let (b, t) = (d.book(), p.t);
    let m = &b.model;
    let Some(&(c, at)) = path.last() else { return };
    let width = 96.min(area.width - 4);
    let filed = b.sources.get(&c).map_or(0, |s| s.facts.len());
    let text = words::formula(m, c).map_or(0, |f| words::fold(&f, width as usize - 8).len().min(6));
    let made = m.precedents(c).len();
    let wants = 10 + text + 5 * filed + if made > 0 { made + 1 } else { 0 };
    let r = middle(area, width, (wants as u16).min(area.height - 6));
    let r = p.panel(r, "Where this comes from");
    let mut y = r.y;
    let crumbs: Vec<_> = path.iter().map(|x| words::name(m, x.0, None)).collect();
    if crumbs.len() > 1 {
        // The end of the path matters most.
        let s = crumbs[..crumbs.len() - 1].join(" › ") + " ›";
        let n = s.chars().count();
        let s: String = if n > r.width as usize { "…".chars().chain(s.chars().skip(n + 1 - r.width as usize)).collect() } else { s };
        p.put(r.x, y, r.width, &s, t.quiet());
    }
    y += 1;
    let cell = m.cell(c);
    p.put(r.x, y, r.width - 20, crumbs.last().unwrap(), t.strong());
    let v = words::value(m, d.state(), c);
    p.right(r.right() - 20, y, 20, &v, t.accent().add_modifier(Modifier::BOLD));
    y += 1;
    p.rule(r.x, y, r.width);
    y += 1;
    let bottom = r.bottom() - 1;
    let say = |p: &mut Pen, y: &mut u16, s: &str, style: Style, most: usize| {
        let all = words::fold(s, r.width as usize);
        let cut = all.len() > most;
        for (i, l) in all.into_iter().take(most).enumerate() {
            if *y < bottom {
                p.put(r.x, *y, r.width, &if cut && i + 1 == most { format!("{l} …") } else { l }, style);
                *y += 1;
            }
        }
    };
    if let Some(f) = words::formula(m, c) {
        say(p, &mut y, &format!("= {f}"), t.text(), 6);
    }
    if !cell.note.is_empty() {
        let lead = match cell.kind {
            Kind::Input => "Assumption: ",
            Kind::Filed if b.is_filed(c) => "Filed figure, ",
            Kind::Filed => "Given: ",
            Kind::Formula => "",
        };
        say(p, &mut y, &format!("{lead}{}", cell.note), t.quiet(), 3);
    }
    if d.is_changed(c) {
        say(p, &mut y, &format!("You changed it from {}", format::alone(cell.unit, m.get(&b.start, c))), t.input(), 1);
    }
    y += 1;
    if let Some(src) = b.sources.get(&c) {
        for f in &src.facts {
            if y + 4 > bottom {
                break;
            }
            let span = f.start.map_or(format!("at {}", dated(f.end)), |s| format!("{} to {}", dated(s), dated(f.end)));
            for (k, v) in [
                ("Tag", format!("{} = {}", f.tag, f.val.normalize())),
                ("Period", span),
                ("Filing", format!("{} filed {}, accession {}", f.form, dated(f.filed), f.accn)),
                ("Read it", d.company.filing_url(&f.accn)),
            ] {
                p.put(r.x, y, 9, k, t.quiet());
                p.put(r.x + 9, y, r.width - 9, &v, t.text());
                y += 1;
            }
            y += 1;
        }
    }
    let from = m.precedents(c);
    if !from.is_empty() && y + 1 < bottom {
        p.heading(r.x, y, r.width, "Made of");
        y += 1;
        let room = (bottom - y) as usize;
        let skip = scroll(at, from.len(), room);
        for (i, &x) in from.iter().enumerate().skip(skip).take(room) {
            let on = i == at;
            let kind = match m.cell(x).kind {
                Kind::Input => "assumption",
                Kind::Filed if b.is_filed(x) => "filed",
                Kind::Filed => "given",
                Kind::Formula => "",
            };
            let row = figure_style(app, d, t, x, RowStyle::Line);
            let f = |s: Style| if on { t.raised(s) } else { s };
            if on {
                p.fill(Rect { x: r.x, y, width: r.width, height: 1 }, t.raised(t.text()));
                p.put(r.x, y, 1, "›", f(t.accent()));
            }
            p.put(r.x + 2, y, r.width - 34, &words::name(m, x, cell.period.as_deref()), f(t.text()));
            p.put(r.right() - 32, y, 11, kind, f(t.quiet()));
            p.right(r.right() - 20, y, 20, &words::value(m, d.state(), x), if on { t.cursor() } else { row });
            y += 1;
        }
    }
    let filed = b.sources.get(&c).is_some_and(|s| !s.facts.is_empty());
    let keys = if filed { "⌫ back   o open the filing   g go to it   esc close" } else { "↑↓ choose   ⏎ go deeper   ⌫ back   g go to it   esc close" };
    p.put(r.x, r.bottom() - 1, r.width, keys, t.quiet());
}

fn help(app: &App, p: &mut Pen, area: Rect) {
    let t = p.t;
    let valued = app.desk.as_ref().is_some_and(|d| d.subject.valued().is_some());
    let table = app.is_table();
    let mut keys = vec![("↑ ↓", "move between lines"), ("⇥", "next section"), ("⏎", "show where a figure comes from, down to the filing")];
    if table {
        keys.insert(1, ("← →", "move between years"));
    }
    keys.push(("[ ]", "previous and next screen"));
    if valued {
        if table {
            keys.push(("- +", "nudge an assumption (_ goes four steps down)"));
            keys.push(("f", "copy an assumption to all later years"));
        } else {
            keys.push(("← →", "nudge an assumption (with shift, four steps)"));
        }
        keys.extend([
            ("e", "type an assumption"),
            ("r", "reset it to its default"),
            ("u  U", "undo, redo"),
            ("c", "next case"),
            ("n", "new case from this one"),
            ("v", "compare all cases"),
            ("g", "tables across two assumptions, on Value, LBO and Merger"),
            ("x", "export to Excel, formulas included"),
        ]);
    }
    if valued {
        keys.push(("a  d", "add a peer or choose a target; drop a peer"));
    }
    keys.extend([
        ("i", "notes on this company and its data"),
        ("/", "go to a company, screen, line or case"),
        ("q", "quit"),
    ]);
    let h = keys.len() as u16 + 9;
    let r = p.panel(middle(area, 72, h), "Keys");
    for (i, (k, what)) in keys.iter().enumerate() {
        p.put(r.x, r.y + i as u16, 6, k, t.accent().add_modifier(Modifier::BOLD));
        p.put(r.x + 8, r.y + i as u16, r.width - 8, what, t.text());
    }
    let y = r.y + keys.len() as u16 + 1;
    p.put(r.x, y, r.width, "Teal", t.input());
    p.put(r.x + 5, y, r.width - 5, "is an assumption you can change. • marks one you have.", t.quiet());
    p.put(r.x, y + 1, r.width, "Everything else is filed or calculated.", t.quiet());
    p.put(r.x, y + 3, r.width, "Models show what assumptions imply. They are not advice.", t.quiet());
}

fn notes(app: &App, p: &mut Pen, area: Rect) {
    let d = app.desk.as_ref().unwrap();
    let t = p.t;
    let mut all = vec![format!("Data: {}.", d.origin), format!("Industry, as SEC codes it: {}.", d.company.industry)];
    if let crate::app::Subject::Filings(_, why) = &d.subject {
        all.push(format!("{why}."));
    }
    all.extend(d.book().warnings.iter().cloned());
    let wants: usize = all.iter().map(|n| words::fold(n, 84).len() + 1).sum::<usize>() + 3;
    let r = p.panel(middle(area, 92, (wants as u16).min(area.height - 6)), "Notes");
    let mut y = r.y;
    for n in all {
        for (i, l) in words::fold(&n, r.width as usize - 2).into_iter().enumerate() {
            if y >= r.bottom() {
                return;
            }
            if i == 0 {
                p.put(r.x, y, 1, "·", t.accent());
            }
            p.put(r.x + 2, y, r.width - 2, &l, t.text());
            y += 1;
        }
        y += 1;
    }
}

fn compare(app: &App, p: &mut Pen, area: Rect) {
    let d = app.desk.as_ref().unwrap();
    let Some(v) = d.subject.valued() else { return };
    let (m, k, t) = (&v.model, &v.keys, p.t);
    let label = 38u16;
    let fits = ((area.width - 12 - label) / 13) as usize;
    let skip = (d.active + 1).saturating_sub(fits);
    let cases: Vec<_> = d.cases.iter().enumerate().skip(skip).take(fits).collect();
    let mut all: Vec<_> = v.compared().into_iter().map(|c| (c, if c == k.value { t.strong() } else { t.text() })).collect();
    let differs = |c: &CellId| {
        let x = |i: usize| m.get(&d.cases[i].state, *c);
        d.is_input(*c) && (1..d.cases.len()).any(|i| x(i) != x(0) && !(x(i).is_nan() && x(0).is_nan()))
    };
    all.extend(m.ids().filter(differs).map(|c| (c, t.input())));
    let wide = label + 13 * cases.len() as u16;
    // Where the case on screen comes from.
    let about = words::fold(&d.cases[d.active].about, wide as usize);
    let h = (all.len() as u16 + 7 + about.len() as u16).min(area.height - 2);
    let r = p.panel(middle(area, wide + 8, h), "Cases side by side");
    for (j, (i, c)) in cases.iter().enumerate() {
        p.right(r.x + label + 13 * j as u16, r.y, 12, &c.name.chars().take(12).collect::<String>(), if *i == d.active { t.accent().add_modifier(Modifier::BOLD) } else { t.strong() });
    }
    let room = (r.height as usize).saturating_sub(4 + about.len());
    for (n, &(c, style)) in all.iter().take(room).enumerate() {
        let y = r.y + 1 + n as u16;
        if n + 1 == room && all.len() > room {
            p.put(r.x, y, r.width, &format!("and {} more that differ", all.len() - n), t.quiet());
            break;
        }
        p.put(r.x, y, label - 1, &words::name(m, c, None), style);
        for (j, (_, case)) in cases.iter().enumerate() {
            p.right(r.x + label + 13 * j as u16, y, 12, &format::alone(m.cell(c).unit, m.get(&case.state, c)), style);
        }
    }
    for (i, l) in about.iter().enumerate() {
        p.put(r.x, r.bottom() - 2 - (about.len() - i) as u16, r.width, l, t.text());
    }
    p.put(r.x, r.bottom() - 1, r.width, "Teal lines are the assumptions that differ.   c next case   esc close", t.quiet());
}

/// Tables across two assumptions, two side by side, as many pairs as the window has room for.
fn grids(app: &App, p: &mut Pen, area: Rect, all: &[(Grid, Vec<Vec<f64>>)], at: usize) {
    const LEFT: u16 = 9;
    const TALL: u16 = 9;
    let d = app.desk.as_ref().unwrap();
    let Some(v) = d.subject.valued() else { return };
    let (m, t) = (&v.model, p.t);
    let cell = if area.width >= 120 { 9 } else { 7 };
    let wide = LEFT + 5 * cell;
    let pairs = all.len().div_ceil(2);
    let room = (area.height.saturating_sub(6) / TALL).max(1) as usize;
    let shown = pairs.min(room);
    let first = if shown == pairs { 0 } else { at.min(pairs - shown) };
    let r = p.panel(middle(area, 2 * wide + 8, shown as u16 * TALL + 4), &format!("What if, {} case", d.cases[d.active].name));
    // A figure that would touch its neighbour goes without its decimals.
    let short = |unit: Unit, x: f64| {
        let s = format::alone(unit, x);
        if s.chars().count() < cell as usize { s } else { format::whole(unit, x) }
    };
    for (n, (g, figures)) in all.iter().enumerate().skip(2 * first).take(2 * shown) {
        let (x, y) = (r.x + (n % 2) as u16 * (wide + 3), r.y + ((n / 2 - first) as u16) * TALL);
        let (what, across) = g.title.rsplit_once(": ").unwrap_or((&g.title, ""));
        p.heading(x, y, wide, what);
        p.put(x, y + 1, wide, across, t.quiet());
        let level = |c: CellId, by: f64| short(m.cell(c).unit, d.get(v.level(c)) + by);
        for (j, by) in (0..).zip(g.over.steps) {
            p.right(x + LEFT + j * cell, y + 2, cell, &level(g.over.lever, by), t.quiet());
        }
        for (i, line) in figures.iter().enumerate() {
            let y = y + 3 + i as u16;
            let name = match &g.down {
                Down::Lever(a) => level(a.lever, a.steps[i]),
                Down::Years(rows) | Down::Lines(rows) => rows[i].0.clone(),
            };
            p.right(x, y, LEFT - 1, &name, t.quiet());
            for (j, x_) in (0..).zip(line) {
                let style = if g.stands(i, j as usize) { t.accent().add_modifier(Modifier::BOLD) } else { t.text() };
                p.right(x + LEFT + j * cell, y, cell, &short(m.cell(g.shows(i)).unit, *x_), style);
            }
        }
    }
    let more = if shown < pairs { "g more tables   " } else { "" };
    p.put(r.x, r.bottom() - 1, r.width, &format!("Each figure is a full run of the model. Marked: as it stands.   {more}esc close"), t.quiet());
}

fn command(app: &App, p: &mut Pen, area: Rect, text: &str, at: usize) {
    let t = p.t;
    let found = app.suggestions(text);
    let room = 8usize;
    let h = found.len().min(room) as u16 + 5;
    let r = Rect { x: area.x + (area.width - 72) / 2, y: area.y + 5, width: 72, height: h.max(6) };
    let r = p.panel(r, "Go to");
    p.put(r.x, r.y, r.width, &format!("{text}▏"), t.strong());
    if text.is_empty() {
        p.put(r.x + 2, r.y, r.width - 2, "a ticker, a screen, a line or a case", t.quiet());
    }
    let skip = (at + 1).saturating_sub(room);
    for (n, (s, _)) in found.iter().enumerate().skip(skip).take(room) {
        let y = r.y + 1 + (n - skip) as u16;
        let on = n == at;
        if on {
            p.put(r.x, y, 1, "›", t.accent());
        }
        p.put(r.x + 2, y, r.width - 2, s, if on { t.strong() } else { t.quiet() });
    }
}

fn pick(app: &App, p: &mut Pen, area: Rect, text: &str, at: usize) {
    let t = p.t;
    let found = app.companies(text);
    let room = 8usize;
    let r = Rect { x: area.x + (area.width - 72) / 2, y: area.y + 5, width: 72, height: (found.len().min(room) as u16 + 5).max(6) };
    let r = p.panel(r, if app.sheet == SheetId::Merger { "Company to buy" } else { "Add a peer" });
    p.put(r.x, r.y, r.width, &format!("{text}▏"), t.strong());
    if text.is_empty() {
        p.put(r.x + 2, r.y, r.width - 2, "a ticker or a name", t.quiet());
        return;
    }
    let skip = (at + 1).saturating_sub(room);
    for (n, (s, _)) in found.iter().enumerate().skip(skip).take(room) {
        let y = r.y + 1 + (n - skip) as u16;
        let on = n == at;
        if on {
            p.put(r.x, y, 1, "›", t.accent());
        }
        p.put(r.x + 2, y, r.width - 2, s, if on { t.strong() } else { t.quiet() });
    }
}

fn contact(app: &App, p: &mut Pen, area: Rect, text: &str, query: &str) {
    let t = p.t;
    let r = p.panel(middle(area, 76, 14), "One thing SEC asks for");
    let say = format!(
        "To look up {query}, the app needs SEC's list of tickers. SEC asks programs that use it to say who is calling. \
         Type a name and an email address, such as Jane Doe jane@example.com. They are kept on this computer and sent only to sec.gov."
    );
    let mut y = r.y;
    for l in words::fold(&say, r.width as usize) {
        p.put(r.x, y, r.width, &l, t.text());
        y += 1;
    }
    p.put(r.x, y + 1, r.width, &format!("{text}▏"), t.input().add_modifier(Modifier::BOLD));
    if let Some(Message::Error(e)) = &app.message {
        p.put(r.x, y + 3, r.width, &format!(" {e} "), t.bad());
    } else {
        p.put(r.x, y + 3, r.width, "⏎ save and look up   esc go back   an SEC company number needs no contact", t.quiet());
    }
}

/// The first screen: the name, and somewhere to start.
fn opening(app: &App, p: &mut Pen, area: Rect) {
    let t = p.t;
    let w = digits::width("TIEOUT").unwrap();
    let x = area.x + (area.width.saturating_sub(w)) / 2;
    let y = area.y + 4;
    digits::draw(p.buf, Rect { x, y, width: w + 1, height: 5 }, "TIEOUT", t.strong());
    p.put(x, y + 6, 60, "Company models that trace every figure to its filing", t.quiet());
    let mut y = y + 9;
    if let Some(q) = app.is_loading() {
        p.put(x, y, 60, &format!("Reading {q}'s filings and today's market…"), t.accent().add_modifier(Modifier::BOLD));
    } else if let Some(m) = &app.message {
        let (s, style) = match m {
            Message::Error(e) => (format!(" ✗ {e} "), t.bad()),
            Message::Info(i) => (i.clone(), t.accent()),
        };
        for l in words::fold(&s, 60).iter().take(3) {
            p.put(x, y, 62, l, style);
            y += 1;
        }
    } else {
        p.put(x, y, 60, "Type a ticker, or start with one of these", t.text());
    }
    y += 2;
    for (ticker, name) in app.known.iter().take((area.bottom().saturating_sub(y + 3)) as usize) {
        p.put(x, y, 7, ticker, t.accent().add_modifier(Modifier::BOLD));
        p.put(x + 7, y, 50, name, t.quiet());
        y += 1;
    }
    p.put(x, area.bottom() - 2, 60, "⏎ go   ctrl-c quit", t.quiet());
}
