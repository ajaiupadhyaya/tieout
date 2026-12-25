//! The screens that go deeper: credit, simulation, real options and the hindcast.

use ratatui::layout::Rect;
use ratatui::style::Modifier;
use tieout_engine::Unit;
use tieout_models::{Choice, Errors, Hindcast, SheetId};

use crate::app::{App, Hit, place};
use crate::deals::{Hits, Look, SIDE, TOP, more, split, split_in, top};
use crate::digits;
use crate::format::{alone, change, grid, price_options};
use crate::view::{Pen, lines, scroll, trouble, unknown};
use crate::words;

fn percent(x: f64) -> String {
    alone(Unit::Percent, x)
}

// --- Credit ------------------------------------------------------------------------------------

/// Said when a company would be worth more than its debts on the lowest earnings it can live on.
const FAR: &str = "Recovery test does not apply";

pub(crate) fn credit(app: &mut App, p: &mut Pen, r: Rect) -> Hits {
    {
        let t = p.t;
        let app = &*app;
        let Some(k) = Look::new(app) else { return vec![] };
        let years = app.current().map_or(vec![], |s| s.columns.clone());
        let cell = k.cell("InterestCoverage");
        let cover = k.get("InterestCoverage");
        // The table gives both agencies' names, Moody's first.
        let name = k.m.rating(cover).map(|r| r.split('/').next_back().unwrap().to_string());
        let line = match (cell.and_then(|c| unknown(k.d, c)), k.cell("DebtCapacity").and_then(|c| unknown(k.d, c))) {
            (Some(s), _) | (None, Some(s)) => Err(s),
            _ => {
                let maker = (2000..4000).contains(&k.d.company.sic);
                let (key, low, high) = if maker { ("AltmanZ", 1.81, 2.99) } else { ("AltmanZ2", 1.10, 2.60) };
                let z = k.get(key);
                let zone = match z {
                    z if z.is_nan() => "No Altman score".to_string(),
                    z if z < low => format!("Altman score {z:.2}: distress"),
                    z if z > high => format!("Altman score {z:.2}: safe"),
                    z => format!("Altman score {z:.2}: in between"),
                };
                let owes = format!("Owes {}, could carry {}. {zone}", k.say("Debt"), k.say("DebtCapacity"));
                Ok(match k.get("LeftForOwners") {
                    _ if k.get("Debt") == 0.0 => owes,
                    x if x > 0.0 => format!("{owes}. {FAR}"),
                    _ => format!("{owes}. A failure would repay {}", k.say("UnsecuredRecovery")),
                })
            }
        };
        let caption = if cover.is_nan() {
            "no rating: a loss, and no interest to pay from it".into()
        } else if cover >= 100.0 { "rating implied by next to no interest to pay".into() } else { format!("rating implied by interest cover of {}", alone(Unit::Multiple, cover)) };
        top(app, p, r, SIDE, &[name.unwrap_or("n/a".into())], cell, &caption, line);

        let x = r.x + SIDE;
        let w = r.width - SIDE;
        p.heading(x, r.y, 16, "Interest cover");
        p.put(x + 17, r.y, w.saturating_sub(17), "█ in a downturn   ▒ in the plan", t.quiet());
        let ahead: Vec<&String> = years.iter().filter(|y| k.cell(&format!("StressCoverage.{y}")).is_some()).take(5).collect();
        let both = |y: &str| (k.get(&format!("Coverage.{y}")), k.get(&format!("StressCoverage.{y}")));
        let most = ahead.iter().map(|y| both(y).0).filter(|x| x.is_finite()).fold(0.0, f64::max);
        let room = w.saturating_sub(27).min(60) as f64;
        for (i, y) in ahead.into_iter().enumerate() {
            let (plan, bad) = both(y);
            let at = r.y + 1 + i as u16;
            p.put(x, at, 7, y, t.text());
            if !plan.is_finite() || most <= 0.0 {
                p.put(x + 8, at, w.saturating_sub(8), "n/a", t.quiet());
                continue;
            }
            let n = |v: f64| if v.is_finite() { (v.clamp(0.0, most) / most * room).round() as usize } else { 0 };
            p.put(x + 8, at, n(plan) as u16, &"▒".repeat(n(plan)), t.quiet());
            p.put(x + 8, at, n(bad) as u16, &"█".repeat(n(bad)), t.text());
            p.put(x + 10 + n(plan).max(n(bad)) as u16, at, 17, &format!("{} › {}", alone(Unit::Multiple, plan), alone(Unit::Multiple, bad)), t.quiet());
        }
    }
    split(app, p, r)
}

// --- Risk --------------------------------------------------------------------------------------

/// Lines for the assumptions at the bottom.
const DRIVERS: u16 = 9;

pub(crate) fn risk(app: &mut App, p: &mut Pen, r: Rect) -> Hits {
    let t = p.t;
    let Some(sim) = app.desk.as_mut().and_then(|d| d.simulation()).cloned() else { return vec![] };
    {
        let app = &*app;
        let Some(k) = Look::new(app) else { return vec![] };
        let price = k.d.get(k.m.keys.price);
        let kept = sim.values.len();
        let nothing = if sim.worthless > 0 { format!(". Worthless in {}", percent(sim.worthless as f64 / kept.max(1) as f64)) } else { String::new() };
        let line = match trouble(k.d) {
            Some(why) if kept == 0 => Err(why),
            _ if kept == 0 => Err("None of the futures has a value".into()),
            _ if price.is_nan() => Ok(format!("The middle 90% lie between {} and {}{nothing}", dollars(sim.at(0.05)), dollars(sim.at(0.95)))),
            _ => Ok(format!("Worth more than today's {} in {}. The middle 90%: {} to {}{nothing}", dollars(price), percent(sim.above(price)), dollars(sim.at(0.05)), dollars(sim.at(0.95)))),
        };
        top(app, p, r, SIDE, &price_options(sim.at(0.5)), Some(k.m.keys.value), &format!("median of {} futures, {} case", count(sim.trials), k.case()), line);

        let (x, w) = (r.x + SIDE, r.width - SIDE);
        p.heading(x, r.y, 14, "What moves it");
        let failed = if sim.failed > 0 { format!("of the spread; {} had no value", count(sim.failed)) } else { "their share of the spread".into() };
        p.put(x + 15, r.y, w.saturating_sub(15), &failed, t.quiet());
        let room = w.saturating_sub(26).min(60) as f64;
        for (i, (name, share)) in sim.drivers.iter().enumerate() {
            let y = r.y + 1 + i as u16;
            p.put(x, y, 16, name, t.text());
            if share.is_finite() {
                let n = (share * room).round() as usize;
                p.put(x + 17, y, n as u16, &"█".repeat(n), t.text());
                p.put(x + 18 + n as u16, y, 7, &percent(*share), t.quiet());
            }
        }

        let low = r.bottom() - DRIVERS;
        let area = Rect { x: r.x + 1, y: r.y + TOP, width: r.width - 2, height: low - r.y - TOP };
        histogram(p, area, &sim, price);
        p.rule(r.x, low - 1, r.width);
    }
    split_in(app, p, Rect { y: r.bottom() - DRIVERS, height: DRIVERS, ..r })
}

fn dollars(x: f64) -> String {
    alone(Unit::PerShare, x)
}
fn count(n: usize) -> String {
    grid(Unit::Shares, n as f64 * 1e6)
}

/// How often each value came up, with today's price marked.
fn histogram(p: &mut Pen, r: Rect, sim: &tieout_models::Simulation, price: f64) {
    let t = p.t;
    if sim.values.is_empty() || r.height < 5 {
        return;
    }
    // The last percent on either side would squeeze the rest into a corner.
    let marks = [price].into_iter().filter(|x| x.is_finite());
    let (mut a, mut b) = marks.fold((sim.at(0.01), sim.at(0.99)), |(a, b), x| (a.min(x), b.max(x)));
    if b - a < 1e-9 {
        (a, b) = (a - 1.0, b + 1.0);
    }
    let n = (r.width / 2) as usize;
    let step = (b - a) / n as f64;
    let mut bins = vec![0.0; n];
    // The futures worth nothing would make one tall bar and flatten the rest.
    for v in sim.values.iter().filter(|v| **v > 0.0) {
        let i = (v - a) / step;
        if (0.0..n as f64).contains(&i) {
            bins[i as usize] += 1.0;
        }
    }
    let at = |v: f64| r.x + (((v - a) / step) as u16).min(n as u16 - 1) * 2;
    let chart = Rect { y: r.y + 1, height: r.height - 4, ..r };
    let middle = |i: usize| a + (i as f64 + 0.5) * step;
    digits::bars(p.buf, chart, &bins, 1, 1, |i| if price.is_finite() && middle(i) < price { t.quiet() } else { t.text() });
    let foot = chart.bottom();
    let mut used: Vec<(u16, u16)> = vec![];
    // The middle first, then the ends: where there is no room, the quarters go unnamed.
    for q in [0.5, 0.05, 0.95, 0.25, 0.75] {
        let v = sim.at(q);
        let s = format!("{:.0}% {}", 100.0 * q, dollars(v));
        let w = s.chars().count() as u16;
        let x = at(v).saturating_sub(w / 2).clamp(r.x, r.right().saturating_sub(w));
        p.put(at(v), foot, 1, "╵", t.quiet());
        if used.iter().all(|u| x + w + 1 < u.0 || x > u.1 + 1) {
            p.put(x, foot + 1, w, &s, if q == 0.5 { t.strong() } else { t.quiet() });
            used.push((x, x + w));
        }
    }
    if sim.worthless > 0 {
        let s = format!("The {} worth nothing are not drawn", percent(sim.worthless as f64 / sim.values.len() as f64));
        let wide = (s.chars().count() as u16).min(r.width);
        p.put(r.right() - wide, r.y + 1, wide, &s, t.quiet());
    }
    if price.is_finite() {
        for y in chart.y..foot {
            p.put(at(price), y, 1, "│", t.accent());
        }
        let today = format!("today {}", dollars(price));
        let wide = today.chars().count() as u16;
        let x = at(price).saturating_sub(wide / 2).clamp(r.x, r.right().saturating_sub(wide));
        p.put(x, r.y, wide, &today, t.accent().add_modifier(Modifier::BOLD));
        if x > r.x + 11 {
            p.put(r.x, r.y, 10, "worth less", t.quiet());
        }
        if x + wide + 11 < r.right() {
            p.put(r.right() - 10, r.y, 10, "worth more", t.text());
        }
    }
}

// --- Options -----------------------------------------------------------------------------------

pub(crate) fn options(app: &mut App, p: &mut Pen, r: Rect) -> Hits {
    let t = p.t;
    let Some(c) = app.desk.as_mut().and_then(|d| d.choices()).cloned() else { return vec![] };
    let Some(sheet) = app.current().cloned() else { return vec![] };
    let app = &*app;
    let Some(k) = Look::new(app) else { return vec![] };
    let mut hits = vec![];
    let line = if c.both.value.is_finite() {
        let when = match (c.expand.now, c.abandon.now) {
            (true, true) => "Either is worth more today than later",
            (true, false) => "Expanding today is worth more than waiting",
            (false, true) => "Closing today is worth more than carrying on",
            _ => "It does not pay to do either yet",
        };
        Ok(format!("On top of the plan's {} a share. {when}", k.say("ValuePerShare")))
    } else if let Some(s) = k.cell("OptionVolatility").and_then(|x| unknown(k.d, x)).or_else(|| trouble(k.d)) {
        Err(s)
    } else if c.business <= 0.0 {
        Err("The plan gives the business no value, so there is nothing for a choice to act on".into())
    } else {
        Err("One of the assumptions leads to an error. Press Enter on n/a to follow it".into())
    };
    top(app, p, r, SIDE, &price_options(c.both.per_share), None, "a share for being able to expand or close", line);

    let (x, w) = (r.x + SIDE, r.width - SIDE);
    p.heading(x, r.y, 18, "Each choice adds");
    let cols = [(18, 10), (28, 9), (37, 8)];
    for (i, s) in ["Value", "A share", "Now"].iter().enumerate() {
        p.right(x + cols[i].0, r.y, cols[i].1, s, t.quiet());
    }
    let act = |x: &Choice, now: &str| if x.value.is_nan() { "n/a".to_string() } else if x.now { now.to_string() } else { "wait".into() };
    for (i, (name, choice, now)) in [("Expand", &c.expand, "expand"), ("Close", &c.abandon, "close"), ("Either of the two", &c.both, "act"), ("The new project", &c.project, "start")].into_iter().enumerate() {
        let y = r.y + 1 + i as u16;
        p.put(x, y, 18, name, if i == 2 { t.strong() } else { t.text() });
        for (j, s) in [alone(Unit::Money, choice.value), dollars(choice.per_share), act(choice, now)].iter().enumerate() {
            p.right(x + cols[j].0, y, cols[j].1, s, if i == 2 { t.strong() } else { t.text() });
        }
    }
    if c.project.value.is_finite() {
        p.put(x, r.y + 5, w, &format!("Started today: {}. Waiting adds {}", alone(Unit::Money, c.start_now), alone(Unit::Money, c.waiting)), t.quiet());
    }

    let area = Rect { y: r.y + TOP, height: r.height - TOP, ..r };
    let rows = &sheet.rows;
    let list = Rect { width: 52, ..area };
    let from = scroll(app.cursor().row, rows.len(), area.height as usize);
    lines(app, p, list, rows, from..rows.len(), app.cursor(), &mut hits);
    more(p, list, from, rows.len());
    let x = r.x + 54;
    for y in area.y..area.bottom() {
        p.put(x - 2, y, 1, "│", t.rule());
    }
    edges(p, Rect { x, width: r.right() - x, ..area }, &c, k.get("OptionVolatility"));
    hits
}

/// The values at which it pays to act, year by year.
fn edges(p: &mut Pen, r: Rect, c: &tieout_models::Choices, volatility: f64) {
    let t = p.t;
    p.heading(r.x, r.y, r.width, "When to act, by what the business is worth");
    let all = &c.both.edges;
    if all.is_empty() || r.height < 8 {
        return;
    }
    let top = c.business * (1.6 * volatility * c.years.sqrt()).exp();
    let (left, w, h) = (r.x + 10, r.width.saturating_sub(11) as usize, r.height as usize - 4);
    let value = |j: usize| top * (h as f64 - j as f64 - 0.5) / h as f64;
    let (mut grows, mut closes) = (false, false);
    for i in 0..w {
        // Neighbouring steps have values between each other's, so the two together are smoother.
        let at = (i * (all.len() - 1) / (w - 1).max(1)).min(all.len() - 1);
        let (a, b) = (all[at], all[(at + 1).min(all.len() - 1)]);
        let (low, high) = (a.1.max(b.1), a.2.min(b.2));
        for j in 0..h {
            let (v, x, y) = (value(j), left + i as u16, r.y + 1 + j as u16);
            if v >= high {
                p.put(x, y, 1, "▒", t.text());
                grows = true;
            } else if v <= low {
                p.put(x, y, 1, "░", t.quiet());
                closes = true;
            }
        }
    }
    // One standard deviation either way: about two futures in three stay inside it.
    for i in 0..w {
        let sd = volatility * (c.years * i as f64 / (w - 1).max(1) as f64).sqrt();
        for v in [c.business * sd.exp(), c.business * (-sd).exp()] {
            let j = (h as f64 * (1.0 - v / top)) as usize;
            if j < h && i % 2 == 0 {
                p.put(left + i as u16, r.y + 1 + j as u16, 1, "·", t.accent());
            }
        }
    }
    for j in (0..h).step_by((h / 5).max(1)) {
        p.right(r.x, r.y + 1 + j as u16, 9, &alone(Unit::Money, value(j)), t.quiet());
    }
    let j = ((h as f64 * (1.0 - c.business / top)) as usize).min(h - 1);
    p.fill(Rect { x: r.x, y: r.y + 1 + j as u16, width: 9, height: 1 }, t.text());
    p.right(r.x, r.y + 1 + j as u16, 9, "today", t.accent().add_modifier(Modifier::BOLD));
    p.put(left, r.y + 1 + j as u16, 1, "█", t.accent());
    let foot = r.y + 1 + h as u16;
    p.put(left, foot, w as u16, "today", t.quiet());
    let end = format!("in {} years", alone(Unit::Number, c.years).trim_end_matches(".00"));
    p.right(left, foot, w as u16, &end, t.quiet());
    let key = [(grows, "▒ expand   "), (closes, "░ close   ")].iter().filter(|x| x.0).map(|x| x.1).collect::<String>();
    p.put(r.x, foot + 1, r.width, &format!("{key}· two futures in three"), t.quiet());
    let never = match (grows, closes) {
        (true, true) => "",
        (true, false) => "Closing does not pay anywhere in this range",
        (false, true) => "Expanding does not pay anywhere in this range",
        _ => "Neither pays anywhere in this range",
    };
    p.put(r.x, foot + 2, r.width, never, t.quiet());
}

// --- Hindcast ----------------------------------------------------------------------------------

pub(crate) fn hindcast(app: &mut App, p: &mut Pen, r: Rect) -> Hits {
    let t = p.t;
    let mut hits = vec![];
    let app = &*app;
    let Some(d) = app.desk.as_ref() else { return hits };
    let h = match d.past() {
        None => {
            p.put(r.x + 1, r.y + 2, r.width - 1, "Making a forecast from each past annual report…", t.accent().add_modifier(Modifier::BOLD));
            return hits;
        }
        Some(Err(why)) => {
            for (i, l) in words::fold(why, r.width as usize - 4).iter().enumerate() {
                p.put(r.x + 1, r.y + 2 + i as u16, r.width - 2, l, t.text());
            }
            return hits;
        }
        Some(Ok(h)) => h,
    };
    let first = &h.horizons[0];
    let line = format!(
        "A guess of no change misses by {}. The 5–95% band held {:.0}% of results; it should hold 90%",
        percent(first.revenue.same),
        100.0 * first.revenue.inside
    );
    top(app, p, r, SIDE, &[percent(first.revenue.typical)], None, "typical miss on revenue, one year ahead", Ok(line));

    let at = app.cursors[place(SheetId::Hindcast)].row.min(h.vintages.len() - 1);
    let v = &h.vintages[at];
    let (x, w) = (r.x + SIDE, r.width - SIDE);
    let year = |y: i32| format!("FY{:02}", y.rem_euclid(100));
    p.heading(x, r.y, w, &format!("From the {} report", year(v.year)));
    p.put(x + 21, r.y, w.saturating_sub(21), &format!("filed {}", v.filed.format("%-d %b %Y")), t.quiet());
    if v.points.is_empty() {
        p.put(x, r.y + 2, w, "No later annual report to check it against yet", t.quiet());
    }
    let cw = ((w - 14) / 5).min(11);
    // Seven columns hold no figure in millions beside its neighbour.
    let small = cw < 9;
    let money = |x: f64| if small { format!("{:.1}", x / 1e9) } else { grid(Unit::Money, x) };
    for (j, q) in v.points.iter().enumerate() {
        let x = x + 14 + j as u16 * cw;
        p.right(x, r.y + 1, cw, &year(q.year), t.strong());
        for (i, s) in [money(q.revenue.forecast), money(q.revenue.actual), percent(q.margin.forecast), percent(q.margin.actual)].iter().enumerate() {
            p.right(x, r.y + 2 + i as u16, cw, s, if i % 2 == 0 { t.input() } else { t.text() });
        }
    }
    if !v.points.is_empty() {
        for (i, s) in [if small { "Revenue, $bn" } else { "Revenue, $m" }, "as reported", "Margin", "as reported"].iter().enumerate() {
            p.put(x, r.y + 2 + i as u16, 14, s, if i % 2 == 0 { t.input() } else { t.text() });
        }
    }

    let area = Rect { y: r.y + TOP, height: r.height - TOP, ..r };
    let left = Rect { width: 52, ..area };
    let y = table(p, left, "Revenue", h, |h| h.revenue, true);
    let mut y = table(p, Rect { y: y + 1, height: area.bottom().saturating_sub(y + 1), ..left }, h.profit, h, |h| h.margin, false) + 1;
    let notes = [
        "This measures error. It is not a trading signal.",
        "Miss: half the forecasts were further off than this.",
        "No change: the same for a guess that nothing changes.",
        "Lean: above zero, plans were mostly too high.",
        "In band: results between the 5% and 95% marks.",
        "Forecasts made a year apart overlap, so these are fewer independent tests than they look.",
    ];
    for n in notes {
        let folded = words::fold(n, 55);
        // A note is shown whole or not at all.
        if y + folded.len() as u16 > area.bottom() {
            break;
        }
        for l in folded {
            p.put(r.x + 1, y, 56, &l, t.quiet());
            y += 1;
        }
    }
    let x = r.x + 60;
    for y in area.y..area.bottom() {
        p.put(x - 2, y, 1, "│", t.rule());
    }
    past(p, Rect { x, width: r.right() - x, ..area }, h, at, &mut hits);
    hits
}

/// Errors by how far ahead the forecast looked.
fn table(p: &mut Pen, r: Rect, name: &str, h: &Hindcast, of: impl Fn(&tieout_models::Horizon) -> Errors, share: bool) -> u16 {
    let t = p.t;
    p.heading(r.x + 1, r.y, 18, name);
    let cols = [(9, 8), (17, 10), (27, 8), (35, 8), (43, 8), (51, 6)];
    for (i, s) in ["Miss", "No change", "Lean", "In band", "Width", "Tests"].iter().enumerate() {
        p.right(r.x + cols[i].0, r.y + 1, cols[i].1, s, t.quiet());
    }
    let mut y = r.y + 2;
    for x in &h.horizons {
        if y >= r.bottom() {
            break;
        }
        let e = of(x);
        p.put(r.x + 2, y, 13, &format!("{} {}", x.ahead, if x.ahead == 1 { "year" } else { "years" }), t.text());
        let points = |v: f64| if share { percent(v) } else { format!("{:.1} pt", 100.0 * v) };
        let lean = if share { change(Unit::Percent, e.bias) } else { change(Unit::Percent, e.bias).replace('%', " pt") };
        for (i, s) in [points(e.typical), points(e.same), lean, format!("{:.0}%", 100.0 * e.inside), points(e.width), x.count.to_string()].iter().enumerate() {
            p.right(r.x + cols[i].0, y, cols[i].1, s, if i == 0 { t.strong() } else { t.quiet() });
        }
        y += 1;
    }
    y
}

/// Reported revenue as bars, and over them the forecast made from the chosen report.
fn past(p: &mut Pen, r: Rect, h: &Hindcast, at: usize, hits: &mut Hits) {
    let t = p.t;
    if r.height < 8 {
        return;
    }
    p.heading(r.x, r.y, r.width, "Revenue, and what was forecast");
    let n = h.vintages.len() as u16;
    let cw = (r.width / n).clamp(2, 7);
    let bar = (cw - 1).max(1);
    let v = &h.vintages[at];
    let chart = Rect { x: r.x, y: r.y + 1, width: (n * cw).min(r.width), height: r.height - 4 };
    let actual: Vec<f64> = h.vintages.iter().map(|v| v.revenue).collect();
    let most = v.points.iter().flat_map(|q| [q.revenue.forecast, q.revenue.band.1]).chain(actual.iter().copied()).filter(|x| x.is_finite()).fold(0.0, f64::max);
    let top = actual.iter().copied().fold(0.0, f64::max);
    // Leave room above the bars for a band that reaches higher.
    let tall = ((top / most * chart.height as f64).round() as u16).clamp(1, chart.height);
    let bars = Rect { y: chart.bottom() - tall, height: tall, ..chart };
    digits::bars(p.buf, bars, &actual, bar, cw - bar, |i| if i == at { t.accent() } else { t.quiet() });
    let height = |x: f64| chart.bottom() - 1 - (((x / top * tall as f64) as u16).min(chart.height - 1));
    for q in &v.points {
        let Some(i) = h.vintages.iter().position(|v| v.year == q.year) else { continue };
        let x = chart.x + i as u16 * cw;
        if q.revenue.band.0.is_finite() {
            for y in height(q.revenue.band.1)..=height(q.revenue.band.0) {
                p.put(x + bar / 2, y, 1, "│", t.input());
            }
        }
        p.put(x, height(q.revenue.forecast), bar, &"━".repeat(bar as usize), t.input());
    }
    for (i, v) in h.vintages.iter().enumerate() {
        let x = chart.x + i as u16 * cw;
        hits.push((Rect { x, y: chart.y, width: cw, height: chart.height + 1 }, Hit::Cell(i, 0)));
        let every = 4_u16.div_ceil(cw) as usize;
        if i == at || i % every == 0 && i.abs_diff(at) >= every {
            p.put(x, chart.bottom(), 2, &format!("{:02}", v.year.rem_euclid(100)), if i == at { t.accent().add_modifier(Modifier::BOLD) } else { t.quiet() });
        }
    }
    p.put(r.x, chart.bottom() + 1, r.width, "━ its forecast   │ 5–95% of futures", t.quiet());
    let more = if h.skipped > 0 { format!("{} older reports could not be used", h.skipped) } else { String::new() };
    p.put(r.x, chart.bottom() + 2, r.width, &more, t.quiet());
}
