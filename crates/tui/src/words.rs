//! Formulas in words.

use tieout_engine::{BinOp, CellId, Expr, Kind, Model};

use crate::format;

/// How tightly the outermost operation binds: sums 1, products 2, powers 3, atoms 4.
struct Piece(String, u8);

fn wrap(p: Piece, least: u8) -> String {
    if p.1 < least { format!("({})", p.0) } else { p.0 }
}

/// A cell's name, with its period only when that differs from `home`.
pub fn name(m: &Model, c: CellId, home: Option<&str>) -> String {
    let cell = m.cell(c);
    match cell.period.as_deref() {
        Some(p) if Some(p) != home => format!("{} {p}", cell.label),
        _ => cell.label.clone(),
    }
}

fn piece(m: &Model, e: &Expr, home: Option<&str>) -> Piece {
    let go = |e: &Expr| piece(m, e, home);
    let list = |v: &[CellId]| v.iter().map(|&c| name(m, c, home)).collect::<Vec<_>>().join(", ");
    match e {
        Expr::Num(x) if x.is_nan() => Piece("an error".into(), 4),
        Expr::Num(x) => {
            let s = format!("{:.4}", x);
            let s = s.trim_end_matches('0').trim_end_matches('.').to_string();
            Piece(if *x < 0.0 { format!("−{}", &s[1..]) } else { s }, if *x < 0.0 { 1 } else { 4 })
        }
        Expr::Cell(c) => Piece(name(m, *c, home), 4),
        Expr::Neg(a) => Piece(format!("−{}", wrap(go(a), 2)), 1),
        Expr::Exp(a) => Piece(format!("e^{}", wrap(go(a), 4)), 3),
        Expr::Sum(v) if v.is_empty() => Piece("0".into(), 4),
        Expr::Sum(v) if v.len() == 1 => go(&v[0]),
        Expr::Sum(v) => {
            let mut s = String::new();
            for (i, e) in v.iter().enumerate() {
                match e {
                    Expr::Neg(a) if i > 0 => s += &format!(" − {}", wrap(go(a), 2)),
                    _ if i > 0 => s += &format!(" + {}", wrap(go(e), 1)),
                    _ => s += &wrap(go(e), 1),
                }
            }
            Piece(s, 1)
        }
        Expr::Bin(BinOp::Sub, a, b) if matches!(&**b, Expr::Num(x) if *x == 0.0) => go(a),
        Expr::Bin(BinOp::Sub, a, b) => Piece(format!("{} − {}", wrap(go(a), 1), wrap(go(b), 2)), 1),
        Expr::Bin(BinOp::Add, a, b) => match &**b {
            Expr::Num(x) if *x == 0.0 => go(a),
            _ if matches!(&**a, Expr::Num(x) if *x == 0.0) => go(b),
            _ => Piece(format!("{} + {}", wrap(go(a), 1), wrap(go(b), 1)), 1),
        },
        Expr::Bin(BinOp::Mul, a, b) => Piece(format!("{} × {}", wrap(go(a), 2), wrap(go(b), 2)), 2),
        Expr::Bin(BinOp::Div, a, b) => Piece(format!("{} ÷ {}", wrap(go(a), 2), wrap(go(b), 3)), 2),
        Expr::Bin(BinOp::Pow, a, b) => Piece(format!("{} ^ {}", wrap(go(a), 4), wrap(go(b), 4)), 3),
        Expr::Bin(op, a, b) => {
            // The floor at zero is so common that it deserves its own words.
            if *op == BinOp::Max && matches!(&**b, Expr::Num(x) if *x == 0.0) {
                return Piece(format!("{}, if positive", wrap(go(a), 2)), 0);
            }
            let which = if *op == BinOp::Max { "higher" } else { "lower" };
            Piece(format!("the {which} of {} and {}", wrap(go(a), 1), wrap(go(b), 1)), 0)
        }
        Expr::IfErr(a, b) => Piece(format!("{}, or {} if that is an error", wrap(go(a), 1), wrap(go(b), 1)), 0),
        Expr::Quantile(q, v) => {
            let which = match (q * 100.0).round() as u32 {
                0 => "the lowest".to_string(),
                50 => "the median".into(),
                100 => "the highest".into(),
                n => format!("the {n}th percentile"),
            };
            Piece(format!("{which} of {}, errors left out", list(v)), 0)
        }
        Expr::Mean(v) => Piece(format!("the average of {}, errors left out", list(v)), 0),
        Expr::SumProduct(a, b) => {
            let pairs: Vec<_> = a.iter().zip(b).map(|(&a, &b)| format!("{} × {}", name(m, a, home), name(m, b, home))).collect();
            Piece(pairs.join(" + "), 1)
        }
        Expr::Lookup(x, from, found) => {
            let column = |v: &[CellId]| v.first().map_or(String::new(), |&c| m.cell(c).label.clone());
            Piece(format!("{}, from the last row whose {} is no more than {}", column(found), column(from), wrap(go(x), 1)), 0)
        }
        Expr::Irr(v, _) => Piece(format!("the yearly return on {}, a year apart", list(v)), 0),
        Expr::IfGt(v) => {
            let [a, b, yes, no] = &**v;
            Piece(format!("if {} > {}: {}; otherwise {}", go(a).0, go(b).0, go(yes).0, go(no).0), 0)
        }
    }
}

/// The formula of a cell, or `None` for a figure that has none.
pub fn formula(m: &Model, c: CellId) -> Option<String> {
    let cell = m.cell(c);
    (cell.kind == Kind::Formula).then(|| piece(m, &cell.expr, cell.period.as_deref()).0)
}

/// A cell's value with its unit.
pub fn value(m: &Model, s: &tieout_engine::State, c: CellId) -> String {
    format::alone(m.cell(c).unit, m.get(s, c))
}

/// Breaks text into lines of at most `width` characters, at spaces.
pub fn fold(text: &str, width: usize) -> Vec<String> {
    let mut lines = vec![String::new()];
    for word in text.split_whitespace() {
        let n = lines.last().unwrap().chars().count();
        if n > 0 && n + 1 + word.chars().count() > width.max(1) {
            lines.push(String::new());
        }
        let line = lines.last_mut().unwrap();
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use tieout_engine::{Builder, Meta, Unit, irr, lookup, mean, sum_product};

    #[test]
    fn averages_pairs_and_tables_read_as_sentences() {
        let mut b = Builder::new();
        let cell = |b: &mut Builder, key: &str, label: &str, x: f64| b.input(Meta::new(key, label, Unit::Number), x);
        let (x, y) = (cell(&mut b, "X", "Growth", 1.0), cell(&mut b, "Y", "Margin", 2.0));
        let floors = [cell(&mut b, "F1", "Cover from", 0.0), cell(&mut b, "F2", "Cover from", 2.0)];
        let found = [cell(&mut b, "S1", "Spread", 0.1), cell(&mut b, "S2", "Spread", 0.2)];
        let mut say = |key: &str, e: Expr| b.formula(Meta::new(key, key, Unit::Number), e);
        let cells = [say("A", mean([x, y])), say("B", sum_product([x, y], [y, x])), say("C", lookup(x, floors, found)), say("D", Expr::Cell(x) - Expr::Num(0.0)), say("E", irr([x, y], 0.1))];
        let m = b.build().unwrap();
        let said = cells.map(|c| formula(&m, c).unwrap());
        assert_eq!(said, [
            "the average of Growth, Margin, errors left out",
            "Growth × Margin + Margin × Growth",
            "Spread, from the last row whose Cover from is no more than Growth",
            "Growth",
            "the yearly return on Growth, Margin, a year apart",
        ]);
    }
}
