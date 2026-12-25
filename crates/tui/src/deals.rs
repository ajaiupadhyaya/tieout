//! The screens for deals: peers, buyout, merger and the range of values.

use ratatui::layout::Rect;
use ratatui::style::Modifier;
use tieout_engine::{CellId, Unit};
use tieout_models::{CompanyModel, SheetId};

use crate::app::{App, Hit, place};
use crate::desk::Desk;
use crate::format::{alone, price_options};
use crate::view::{Pen, body, lines, loud, scroll, unknown};
use crate::words;

pub(crate) type Hits = Vec<(Rect, Hit)>;

/// The figures of the open company in the active case.
pub(crate) struct Look<'a> {
    pub d: &'a Desk,
    pub m: &'a CompanyModel,
}
impl<'a> Look<'a> {
    pub fn new(app: &'a App) -> Option<Look<'a>> {
        let d = app.desk.as_ref()?;
        Some(Look { d, m: d.subject.valued()? })
    }
    pub fn cell(&self, key: &str) -> Option<CellId> {
        self.m.model.find(key)
    }
    pub fn get(&self, key: &str) -> f64 {
        self.cell(key).map_or(f64::NAN, |c| self.d.get(c))
    }
    pub fn say(&self, key: &str) -> String {
        self.cell(key).map_or("n/a".into(), |c| alone(self.m.model.cell(c).unit, self.d.get(c)))
    }
    pub fn case(&self) -> String {
        self.d.cases[self.d.active].name.to_lowercase()
    }
}

/// The loud figure with its caption, and a line under both across the screen.
pub(crate) fn top(app: &App, p: &mut Pen, r: Rect, side: u16, options: &[String], cell: Option<CellId>, caption: &str, line: Result<String, String>) {
    let t = p.t;
    loud(p, Rect { x: r.x + 1, y: r.y, width: side - 4, height: 5 }, options, t.glow(t.strong(), cell.map_or(0.0, |c| app.heat(c))));
    p.put(r.x + 1, r.y + 5, side - 3, caption, t.strong());
    match line {
        Ok(s) => p.put(r.x + 1, r.y + 6, r.width - 1, &s, t.quiet()),
        Err(s) => {
            let w = (s.chars().count() as u16 + 2).min(r.width - 1);
            p.put(r.x + 1, r.y + 6, w, &format!(" {s} "), t.bad());
        }
    }
    p.rule(r.x, r.y + 7, r.width);
}
/// Width of the loud figure's column.
pub(crate) const SIDE: u16 = 50;
/// Lines the top takes.
pub(crate) const TOP: u16 = 8;

/// A percentage for the loud figures, which have a minus sign but no typographic one.
fn signed(v: f64) -> String {
    if v < 0.0 { format!("-{}", alone(Unit::Percent, -v)) } else { alone(Unit::Percent, v) }
}

/// What is still being read.
fn reading(app: &App) -> Option<String> {
    let s = &app.search;
    (!s.waiting.is_empty()).then(|| format!("Reading {}…", s.waiting.join(", ")))
}
/// What could not be read.
fn unread(app: &App) -> Option<String> {
    let f = &app.search.failed;
    let more = match f.len() {
        0 => return None,
        1 => String::new(),
        2 => ", and one other failed too".into(),
        n => format!(", and {} others failed too", n - 1),
    };
    Some(format!("{}{more}", f[0].1))
}

// --- Peers -------------------------------------------------------------------------------

pub(crate) fn peers(app: &mut App, p: &mut Pen, r: Rect) -> Hits {
    let t = p.t;
    let Some(sheet) = app.current().cloned() else { return vec![] };
    let mut cur = app.cursor();
    let label = if r.width >= 130 { 34 } else { 26 };
    // Each part of the screen has columns of its own, as wide as its figures need.
    let mut starts: Vec<usize> = (0..sheet.rows.len()).filter(|&i| i == 0 || !sheet.rows[i].names.is_empty()).collect();
    starts.push(sheet.rows.len());
    let part_of = |row: usize| starts.partition_point(|&s| s <= row).clamp(1, starts.len() - 1) - 1;
    let widths: Vec<Vec<u16>> = {
        let Some(d) = app.desk.as_ref() else { return vec![] };
        let m = &d.book().model;
        let figure = |c: tieout_engine::CellId| crate::format::grid(m.cell(c).unit, d.get(c)).trim_end_matches(')').chars().count() as u16 + 2;
        starts
            .windows(2)
            .map(|w| {
                let rows = &sheet.rows[w[0]..w[1]];
                let n = rows.iter().map(|r| r.cells.len()).max().unwrap_or(0).max(1);
                let mut need: Vec<u16> = (0..n).map(|j| rows.iter().filter(|r| r.cells.len() > 1).filter_map(|r| r.cells.get(j).copied().flatten()).map(figure).max().unwrap_or(0).max(8)).collect();
                let extra = (r.width - label).saturating_sub(need.iter().sum()) / n as u16;
                need.iter_mut().for_each(|w| *w += extra.min(3));
                need
            })
            .collect()
    };
    let fits = |part: usize, from: usize| {
        let mut x = r.x + label;
        widths[part].iter().copied().enumerate().skip(from).map_while(|(i, w)| { let at = x; x += w; (x <= r.right()).then_some((i, at, w)) }).collect::<Vec<_>>()
    };
    let mine = part_of(cur.row);
    let n = widths[mine].len();
    cur.col = cur.col.min(n - 1);
    cur.left = cur.left.min(cur.col);
    while !fits(mine, cur.left).iter().any(|c| c.0 == cur.col) {
        cur.left += 1;
    }
    while cur.left > 0 && fits(mine, cur.left - 1).len() == n - (cur.left - 1) {
        cur.left -= 1;
    }
    let head = r.y + TOP;
    let room = (r.bottom() - head - 3) as usize;
    cur.top = scroll(cur.row, sheet.rows.len(), room);
    app.cursors[place(SheetId::Peers)] = cur;
    app.page = room.saturating_sub(2).max(1);

    let app = &*app;
    let Some(k) = Look::new(app) else { return vec![] };
    let mut hits = vec![];
    let ticker = &k.m.ticker;
    let ahead = sheet.columns[8].rsplit(", ").next().unwrap_or_default().to_string();
    let mid = k.get("CompsMid.EvEbitdaAhead");
    let n = k.d.peers.len();
    let line = match reading(app) {
        Some(s) => Ok(s),
        None if n == 0 => match unread(app) {
            Some(s) => Err(s),
            None => Ok(format!("No large US company shares {ticker}'s line of business. Press a to add peers of your own")),
        },
        None => {
            let with = k.d.peers.iter().filter(|p| k.get(&format!("PeerEvEbitdaAhead.{}", p.ticker)).is_finite()).count();
            let of = if with == n { format!("{n} peers") } else { format!("the {with} of {n} peers that have one") };
            let (low, high) = (k.say("CompsLow.EvEbitdaAhead"), k.say("CompsHigh.EvEbitdaAhead"));
            let lost = unread(app).map_or(String::new(), |s| format!(". {s}"));
            Ok(format!("At the median {} of {of}. The 25th to 75th percentile gives {low} to {high}{lost}", k.say("StatMedian.EvEbitdaAhead")))
        }
    };
    top(app, p, r, SIDE, &price_options(mid), k.cell("CompsMid.EvEbitdaAhead"), &format!("per share at peers' EV ÷ EBITDA, {ahead}"), line);
    scatter(&k, p, Rect { x: r.x + SIDE, y: r.y, width: r.width - SIDE, height: 6 }, &ahead);

    // Only the part with the cursor moves sideways.
    let from = |part: usize| if part == mine { cur.left } else { 0 };
    let on_top = part_of(cur.top);
    let cols = fits(on_top, from(on_top));
    // The headings that stay in place are those of the part that the first row on screen belongs to.
    let first = ["Market", "EV", "Growth", "Margin", "Revenue", "EBITDA", "EBIT", "P/E", "Revenue", "EBITDA", "EBIT", "P/E"];
    let part = sheet.rows[..=cur.top.min(sheet.rows.len() - 1)].iter().rfind(|r| !r.names.is_empty());
    let names: Vec<&str> = part.map_or(first.to_vec(), |r| r.names.iter().map(|n| n.0.as_str()).collect());
    if let Some(r0) = part {
        p.heading(r.x + 1, head, label - 2, &r0.label);
    }
    for (from, name) in [(4, "EV ÷ …, LTM".to_string()), (8, format!("EV ÷ …, {ahead}"))].into_iter().filter(|_| part.is_none()) {
        if let Some(first) = cols.iter().find(|c| c.0 >= from && c.0 < from + 4) {
            let w: u16 = cols.iter().filter(|c| c.0 >= from && c.0 < from + 4).map(|c| c.2).sum();
            p.put(first.1 + 1, head, w - 1, &format!("{name} {}", "─".repeat(40)).chars().take(w as usize - 2).collect::<String>(), t.quiet());
        }
    }
    for &(i, x, w) in &cols {
        let style = if i == cur.col && on_top == mine { t.accent().add_modifier(Modifier::BOLD) } else { t.quiet() };
        p.right(x, head + 1, w, &format!("{} ", names.get(i).unwrap_or(&"")), style);
    }
    if from(on_top) > 0 {
        p.put(r.x + label - 1, head + 1, 1, "‹", t.accent());
    }
    if cols.last().is_some_and(|c| c.0 + 1 < widths[on_top].len()) {
        p.put(r.right() - 1, head + 2, 1, "›", t.accent());
    }
    p.rule(r.x, head + 2, r.width - 1);
    let last = (cur.top + room).min(sheet.rows.len());
    for part in on_top..=part_of(last - 1) {
        let rows = cur.top.max(starts[part])..last.min(starts[part + 1]);
        let at = Rect { y: head + 3 + (rows.start - cur.top) as u16, height: rows.len() as u16, ..r };
        body(app, p, at, &sheet.rows, rows, label, &fits(part, from(part)), cur, &mut hits);
    }
    hits
}

/// Multiple against growth, one name per company, with the line that fits the peers.
fn scatter(k: &Look, p: &mut Pen, r: Rect, ahead: &str) {
    let t = p.t;
    let own = &k.m.ticker;
    let mut pts: Vec<(String, f64, f64)> =
        k.d.peers.iter().map(|x| (x.ticker.clone(), k.get(&format!("PeerGrowth.{}", x.ticker)), k.get(&format!("PeerEvEbitdaAhead.{}", x.ticker)))).collect();
    pts.push((own.clone(), k.get("OwnGrowth"), k.get("OwnEvEbitdaAhead")));
    pts.retain(|x| x.1.is_finite() && x.2.is_finite());
    p.heading(r.x, r.y, r.width, &format!("EV ÷ EBITDA against growth, {ahead}"));
    if pts.len() < 3 {
        p.put(r.x, r.y + 1, r.width, "Drawn once two peers have both figures", t.quiet());
        return;
    }
    let span = |f: fn(&(String, f64, f64)) -> f64| {
        let (a, b) = pts.iter().map(f).fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), x| (a.min(x), b.max(x)));
        (a, (b - a).max(1e-9))
    };
    let ((x0, dx), (y0, dy)) = (span(|x| x.1), span(|x| x.2));
    // Room for the scale on the left and for a name to the right of the last point.
    let (left, h) = (r.x + 7, r.height - 2);
    let w = r.width.saturating_sub(16).min(70);
    let col = |x: f64| left + ((x - x0) / dx * (w - 1) as f64).round() as u16;
    let row = |y: f64| r.y + 1 + ((1.0 - (y - y0) / dy) * (h - 1) as f64).round() as u16;
    for (y, v) in [(r.y + 1, y0 + dy), (r.y + h, y0)] {
        p.right(r.x, y, 6, &alone(Unit::Multiple, v), t.quiet());
    }
    let (slope, start) = (k.get("FitSlope"), k.get("FitIntercept"));
    if slope.is_finite() {
        for i in 0..w {
            let y = start + slope * (x0 + dx * i as f64 / (w - 1) as f64);
            if y >= y0 && y <= y0 + dy && i % 2 == 0 {
                p.put(left + i, row(y), 1, "·", t.rule());
            }
        }
    }
    // The company itself last, so that nothing covers it.
    let mut taken: Vec<(u16, u16, u16)> = vec![];
    for (name, x, y) in pts.iter().rev() {
        let (cx, cy, n) = (col(*x), row(*y), name.chars().count() as u16);
        let style = if name == own { t.accent().add_modifier(Modifier::BOLD) } else { t.text() };
        let free = |a: u16, b: u16| !taken.iter().any(|z| z.0 == cy && a <= z.2 && z.1 <= b);
        if free(cx, cx + n + 1) {
            p.put(cx, cy, n + 1, &format!("•{name}"), style);
            taken.push((cy, cx, cx + n));
        } else if free(cx, cx) {
            p.put(cx, cy, 1, "•", style);
            taken.push((cy, cx, cx));
        }
    }
    let fit = if slope.is_finite() { format!("   the line explains {} of the differences", k.say("FitR2")) } else { String::new() };
    let axis = format!("{} growth to {}{fit}", alone(Unit::Percent, x0), alone(Unit::Percent, x0 + dx));
    p.put(left, r.y + r.height - 1, r.right().saturating_sub(left), &axis, t.quiet());
}

// --- Terms on the left, years on the right ---------------------------------------------------

/// A list of single figures beside a table by year. A narrow window shows the one the
/// cursor is in.
pub(crate) fn split(app: &mut App, p: &mut Pen, r: Rect) -> Hits {
    split_in(app, p, Rect { y: r.y + TOP, height: r.height - TOP, ..r })
}

pub(crate) fn split_in(app: &mut App, p: &mut Pen, area: Rect) -> Hits {
    let (t, r) = (p.t, area);
    let Some(sheet) = app.current().cloned() else { return vec![] };
    let mut cur = app.cursor();
    let (rows, terms) = (&sheet.rows, sheet.terms);
    app.page = area.height.saturating_sub(3).max(1) as usize;
    let both = r.width >= 128;
    let in_terms = cur.row < terms;
    let list = Rect { width: if both { 52 } else { 46 }, ..area };
    // Nine columns hold any figure in millions below a trillion dollars. Years that do not
    // fit are reached by moving to them.
    let n = sheet.columns.len().max(1);
    let shown = (((r.width - if both { list.width + 2 } else { 0 }).saturating_sub(26) / 9) as usize).clamp(1, n);
    cur.left = cur.left.min(cur.col).max((cur.col + 1).saturating_sub(shown)).min(n - shown);
    app.cursors[place(app.sheet)] = cur;
    let app = &*app;
    let d = app.desk.as_ref().unwrap();
    let mut hits = vec![];
    if both || in_terms {
        let from = scroll(cur.row.min(terms.saturating_sub(1)), terms, area.height as usize);
        lines(app, p, list, rows, from..terms, cur, &mut hits);
        more(p, list, from, terms);
        if !both {
            // Beside each figure, what it rests on.
            let m = &d.book().model;
            let x = r.x + list.width + 1;
            for (hit, h) in &hits {
                let Hit::Cell(i, _) = h else { continue };
                let Some(c) = rows[*i].cells[0] else { continue };
                let cell = m.cell(c);
                let note = if cell.note.is_empty() { words::formula(m, c).unwrap_or_default() } else { cell.note.clone() };
                p.put(x, hit.y, r.right() - x, &note, t.quiet());
            }
        }
    }
    if both || !in_terms {
        let x = if both { r.x + list.width + 2 } else { r.x };
        if both {
            for y in area.y..area.bottom() {
                p.put(x - 2, y, 1, "│", t.rule());
            }
        }
        let right = Rect { x, width: r.right() - x, ..area };
        let label = right.width.saturating_sub(shown as u16 * 9).clamp(26, 40);
        let cw = ((right.width - label) / shown as u16).min(12);
        let cols: Vec<_> = (0..shown).map(|i| (cur.left + i, right.x + label + i as u16 * cw, cw)).collect();
        if cur.left > 0 {
            p.put(right.x + label - 1, right.y, 1, "‹", t.accent());
        }
        if cur.left + shown < n {
            p.put(right.right() - 1, right.y, 1, "›", t.accent());
        }
        for &(i, x, w) in &cols {
            let style = if i == cur.col && !in_terms { t.accent().add_modifier(Modifier::BOLD) } else if i < sheet.actual { t.quiet() } else { t.strong() };
            p.right(x, right.y, w, &format!("{} ", sheet.columns[i]), style);
        }
        let table = Rect { y: right.y + 1, height: right.height - 1, ..right };
        let len = rows.len() - terms;
        let from = terms + if in_terms { 0 } else { scroll(cur.row - terms, len, table.height as usize) };
        body(app, p, table, rows, from..rows.len(), label, &cols, cur, &mut hits);
    }
    hits
}

/// Marks that a list goes on above or below.
pub(crate) fn more(p: &mut Pen, r: Rect, from: usize, len: usize) {
    let s = p.t.accent();
    if from > 0 {
        p.put(r.right() - 1, r.y, 1, "↑", s);
    }
    if from + (r.height as usize) < len {
        p.put(r.right() - 1, r.bottom() - 1, 1, "↓", s);
    }
}

// --- Buyout ------------------------------------------------------------------------------------

pub(crate) fn buyout(app: &mut App, p: &mut Pen, r: Rect) -> Hits {
    {
        let app = &*app;
        let Some(k) = Look::new(app) else { return vec![] };
        let years = &app.current().unwrap().columns;
        let cell = k.cell("SponsorIrr");
        let irr = k.get("SponsorIrr");
        let line = match shortfall(&k, years) {
            Some(why) => Err(why),
            None => Ok(format!(
                "{} a share, {} above today. {} in, {} out after {} years. {}",
                k.say("OfferPrice"),
                k.say("OfferPremium"),
                k.say("SponsorEquity"),
                k.say(&format!("ExitEquity.{}", years.last().unwrap())),
                years.len() - 1,
                if k.get("MaxPrice").is_nan() { format!("No price is low enough for a {} return", k.say("TargetIrr")) } else { format!("A {} return allows at most {}", k.say("TargetIrr"), k.say("MaxPrice")) },
            )),
        };
        let options = [signed(irr)];
        top(app, p, r, SIDE, &options, cell, &format!("yearly return to the sponsor, {} case", k.case()), line);
        let parts = [("EBITDA growth", "FromGrowth"), ("Change in multiple", "FromMultiple"), ("Debt repaid", "FromDebt"), ("Fees", "FromFees"), ("Outside owners", "FromOutside")];
        let parts: Vec<_> = parts.iter().map(|(n, key)| (n.to_string(), k.get(key))).collect();
        sides(p, Rect { x: r.x + SIDE, y: r.y, width: r.width - SIDE, height: 6 }, &format!("Gain of {}, made of", k.say("BuyoutGain")), &parts);
    }
    split(app, p, r)
}

/// Why there is no return, or what would go wrong before the sale.
fn shortfall(k: &Look, years: &[String]) -> Option<String> {
    let irr = k.cell("SponsorIrr")?;
    if k.d.get(irr).is_nan() {
        if let Some(s) = unknown(k.d, irr) {
            return Some(s);
        }
        if !k.m.model.loop_errors(k.d.state()).is_empty() {
            return Some("Interest and cash do not settle at these assumptions".into());
        }
        if k.get("SponsorEquity") <= 0.0 {
            return Some("Debt covers the whole price, so the sponsor puts in nothing and there is no return to measure".into());
        }
        return Some("One of the assumptions leads to an error. Press Enter on n/a to follow it".into());
    }
    let first = |key: &str, bad: fn(f64) -> bool| years[1..].iter().find(|y| bad(k.get(&format!("{key}.{y}"))));
    if let Some(y) = first("FundingGap", |x| x > 0.0) {
        return Some(format!("From {y} the revolver is full and new money is needed, {} at most. The return holds only if someone puts it in", k.say("MoneyShort")));
    }
    let breaks: Vec<String> = [("LeverageRoom", "debt ÷ EBITDA"), ("CoverageRoom", "interest cover")]
        .iter()
        .filter_map(|(key, name)| Some(format!("{name} breaks its covenant in {}", first(key, |x| x < 0.0)?)))
        .collect();
    if breaks.is_empty() {
        return (k.d.get(irr) <= -1.0).then(|| "The debt is worth more than the business at the sale, so the sponsor loses everything".into());
    }
    let mut s = breaks.join(", and ");
    s[..1].make_ascii_uppercase();
    Some(s)
}

/// Bars to either side of zero.
fn sides(p: &mut Pen, r: Rect, title: &str, parts: &[(String, f64)]) {
    let t = p.t;
    p.heading(r.x, r.y, r.width, title);
    let far = |neg: bool| parts.iter().map(|x| if neg { -x.1 } else { x.1 }).filter(|x| x.is_finite()).fold(0.0, f64::max);
    let (down, up) = (far(true), far(false));
    let label = 20;
    let room = r.width.saturating_sub(label + 12).min(60) as f64;
    if down + up <= 0.0 {
        return;
    }
    let zero = r.x + label + (down / (down + up) * room).round() as u16;
    for (i, (name, v)) in parts.iter().enumerate() {
        let y = r.y + 1 + i as u16;
        p.put(r.x, y, label - 1, name, t.text());
        let n = (v.abs() / (down + up) * room).round() as u16;
        if v.is_finite() {
            let (x, mark, style) = if *v < 0.0 { (zero - n.min(zero - r.x), "▒", t.quiet()) } else { (zero, "█", t.text()) };
            p.put(x, y, n, &mark.repeat(n as usize), style);
        }
        p.right(r.x + label + room as u16, y, 11, &alone(Unit::Money, *v), t.quiet());
    }
}

// --- Merger --------------------------------------------------------------------------------------

pub(crate) fn merger(app: &mut App, p: &mut Pen, r: Rect) -> Hits {
    let t = p.t;
    let Some(sheet) = app.current() else { return vec![] };
    if sheet.rows.is_empty() {
        let own = &app.desk.as_ref().unwrap().book().ticker;
        p.put(r.x + 1, r.y + 1, r.width - 2, &format!("What would {own} gain by buying another company?"), t.strong());
        let (s, style) = match reading(app) {
            Some(s) => (format!("{s} The merger starts with the largest one smaller than {own}"), t.accent()),
            _ => ("Press a to choose the company to buy".into(), t.quiet()),
        };
        p.put(r.x + 1, r.y + 3, r.width - 2, &s, style);
        return vec![];
    }
    {
        let app = &*app;
        let Some(k) = Look::new(app) else { return vec![] };
        let year = &sheet.columns[0];
        let (own, other) = (&k.m.ticker, &k.d.target.as_ref().unwrap().ticker);
        let cell = k.cell(&format!("Accretion.{year}"));
        let v = k.get(&format!("Accretion.{year}"));
        let line = if v.is_finite() {
            let wait = app.search.waiting.first().map_or(String::new(), |w| format!(". Reading {w}…"));
            let even = sheet.columns.iter().rfind(|y| k.get(&format!("BreakEven.{y}")).is_finite());
            let need = even.map_or(String::new(), |y| {
                let x = k.get(&format!("BreakEven.{y}"));
                if x > 0.0 { format!(". Breaks even in {y} with {} of yearly savings", alone(Unit::Money, x)) } else { format!(". Needs no savings to break even in {y}") }
            });
            let last = sheet.columns.last().unwrap();
            let earned = format!(". Returns {} in {last}, capital costs {}", k.say(&format!("DealReturn.{last}")), k.say("Wacc"));
            Ok(format!("{own} buys {other} for {}, {} a share{need}{earned}{wait}", k.say("DealEquity"), k.say("DealPrice")))
        } else if let Some(s) = cell.and_then(|c| unknown(k.d, c)) {
            Err(s)
        } else if k.get(&format!("OwnEps.{year}")) <= 0.0 {
            Err(format!("{own} is not expected to earn anything in {year}, so there is no figure to compare with"))
        } else {
            Err("One of the assumptions leads to an error. Press Enter on n/a to follow it".into())
        };
        top(app, p, r, SIDE, &[signed(v)], cell, &format!("change in earnings per share, {year}"), line);

        let x = r.x + SIDE;
        let w = r.width - SIDE;
        p.heading(x, r.y, w, "Who brings what, and who owns it");
        let bar = w.saturating_sub(40).min(50);
        for (i, (name, key)) in [("Revenue", "ContributionRevenue"), ("EBITDA", "ContributionEbitda"), ("Net income", "ContributionNetIncome"), ("Market value", "ContributionCap"), ("Shares after", "HoldersShare")].iter().enumerate() {
            let y = r.y + 1 + i as u16;
            let part = k.get(key);
            p.put(x, y, 13, name, if i == 4 { t.strong() } else { t.text() });
            if !part.is_finite() {
                let lacks = k.cell(key).is_some_and(|c| unknown(k.d, c).is_some());
                p.put(x + 14, y, w - 14, if lacks { "n/a until the missing figure is typed" } else { "n/a, because one of them makes a loss" }, t.quiet());
                continue;
            }
            let n = (part.clamp(0.0, 1.0) * bar as f64).round() as u16;
            p.right(x + 14, y, 12, &format!("{own} {}", alone(Unit::Percent, part)), t.quiet());
            p.put(x + 27, y, n, &"█".repeat(n as usize), t.text());
            p.put(x + 27 + n, y, bar - n, &"▒".repeat((bar - n) as usize), t.quiet());
            p.put(x + 28 + bar, y, w.saturating_sub(28 + bar), other, t.quiet());
        }
    }
    split(app, p, r)
}

// --- Range of values --------------------------------------------------------------------------------

pub(crate) fn range(app: &mut App, p: &mut Pen, r: Rect) -> Hits {
    let t = p.t;
    let all = app.desk.as_mut().unwrap().ranges().to_vec();
    let app = &*app;
    let Some(k) = Look::new(app) else { return vec![] };
    let (cur, price) = (app.cursor(), k.d.get(k.m.keys.price));
    let mids: Vec<f64> = all.iter().filter(|x| !x.history && x.mid.is_finite()).map(|x| x.mid).collect();
    let (low, high) = mids.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), x| (a.min(*x), b.max(*x)));
    let options = if mids.is_empty() { vec!["n/a".to_string()] } else { vec![format!("${low:.2}-{high:.2}"), format!("${low:.0}-{high:.0}")] };
    let below = mids.iter().filter(|x| **x < price).count();
    let line = match reading(app) {
        Some(s) => Ok(s),
        // The peers' screen names those that could not be read.
        None if price.is_finite() && !mids.is_empty() => Ok(match below {
            0 => format!("Today's price of {} is below the middle of every method", alone(Unit::PerShare, price)),
            n if n == mids.len() => format!("Today's price of {} is above the middle of every method", alone(Unit::PerShare, price)),
            n => format!("Today's price of {} is above the middle of {n} of {} methods", alone(Unit::PerShare, price), mids.len()),
        }),
        _ => Ok(String::new()),
    };
    top(app, p, r, r.width, &options, None, &format!("per share, middle of {} methods, {} case", mids.len(), k.case()), line);

    let ends = all.iter().flat_map(|x| [x.low, x.mid, x.high]).chain([price]).filter(|x| x.is_finite());
    let (a, b) = ends.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), x| (a.min(x), b.max(x)));
    let mut hits = vec![];
    if a >= b {
        return hits;
    }
    let label = if r.width >= 130 { 40 } else { 34 };
    let (x0, w) = (r.x + label + 10, r.width.saturating_sub(label + 21));
    let at = |v: f64| x0 + ((v - a) / (b - a) * (w - 1) as f64).round() as u16;
    let y0 = r.y + TOP + 1;
    let step = ((r.bottom().saturating_sub(y0 + 1)) / all.len().max(1) as u16).clamp(1, 3);
    let end = y0 + 1 + step * all.len() as u16;
    if price.is_finite() {
        let s = format!("today {}", alone(Unit::PerShare, price));
        let n = s.chars().count() as u16;
        p.put(at(price).saturating_sub(n / 2).clamp(r.x, r.right() - n), y0 - 1, n, &s, t.accent().add_modifier(Modifier::BOLD));
        for y in y0..end.min(r.bottom()) {
            p.put(at(price), y, 1, "│", t.accent());
        }
    }
    for (i, x) in all.iter().enumerate() {
        let y = y0 + 1 + i as u16 * step;
        if y >= r.bottom() {
            break;
        }
        let on = cur.row == i;
        if on {
            p.put(r.x, y, 1, "›", t.accent());
        }
        p.put(r.x + 2, y, label - 2, &x.label, if on { t.accent().add_modifier(Modifier::BOLD) } else { t.text() });
        if step > 1 && y + 1 < r.bottom() {
            // Nothing but the line at today's price stands under the bars.
            let room = if price.is_finite() { at(price).saturating_sub(r.x + 3) } else { r.width - 3 };
            p.put(r.x + 2, y + 1, room.max(label), &x.note, t.quiet());
        }
        hits.push((Rect { x: r.x, y, width: r.width, height: step }, Hit::Cell(i, 0)));
        if !x.low.is_finite() || !x.high.is_finite() {
            let c = x.cell.and_then(|c| unknown(k.d, c));
            p.put(x0, y, w, &c.unwrap_or("n/a: no usable figure to apply it to".into()), t.quiet());
            continue;
        }
        let (l, h) = (at(x.low), at(x.high));
        p.put(l, y, (h + 1).saturating_sub(l), &if x.history { "─" } else { "▒" }.repeat((h + 1).saturating_sub(l) as usize), if x.history { t.quiet() } else { t.text() });
        if x.mid.is_finite() {
            p.put(at(x.mid), y, 1, "█", t.strong());
        }
        if price.is_finite() && at(price) >= l && at(price) <= h {
            p.put(at(price), y, 1, "│", t.accent());
        }
        p.right(l.saturating_sub(10), y, 9, &alone(Unit::PerShare, x.low), t.quiet());
        p.put(h + 2, y, 9, &alone(Unit::PerShare, x.high), t.quiet());
    }
    hits
}
