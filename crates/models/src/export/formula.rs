//! A formula of the model as spreadsheet text, with brackets only where they are needed.

use std::cell::Cell;

use tieout_engine::{BinOp, CellId, Expr};

/// Where a cell is: which tab, and row and column counted from zero.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Spot {
    pub sheet: usize,
    pub row: u32,
    pub col: u16,
}

pub fn letters(col: u16) -> String {
    let (mut n, mut s) = (col as u32 + 1, String::new());
    while n > 0 {
        s.insert(0, (b'A' + ((n - 1) % 26) as u8) as char);
        n = (n - 1) / 26;
    }
    s
}

impl Spot {
    pub fn cell(self) -> String {
        format!("{}{}", letters(self.col), self.row + 1)
    }

    /// The cell with a dollar before its column and its row, so that a copy of the formula still reads it.
    pub fn fixed(self) -> String {
        format!("${}${}", letters(self.col), self.row + 1)
    }
}

/// How the cells a formula reads are written.
#[derive(Clone, Copy)]
pub enum Refs<'a> {
    /// All of them relative.
    Plain,
    /// The first cell the formula reads is held in place if the first of these says so, and so on.
    Held(&'a [bool]),
    /// By their distance from this cell unless held. Two formulas are the same when this text is.
    From(Spot, &'a [bool]),
}

/// The formula with its cells left out: two formulas of one shape differ only in what they read.
pub fn shape(e: &Expr) -> String {
    let text = format!("{e:?}");
    let mut parts = text.split("CellId(");
    let first = parts.next().unwrap_or_default().to_string();
    first + &parts.map(|p| p.split_once(')').map_or(p, |x| x.1)).collect::<Vec<_>>().join("#")
}

/// Every cell a formula reads, as often as it is written, in the order it is written.
pub fn reads(e: &Expr) -> Vec<CellId> {
    let mut out = vec![];
    e.for_each_cell(&mut |c| out.push(c));
    out
}

/// How tightly each kind of formula holds together. A spreadsheet binds a leading minus
/// tighter than a power, so `-2^2` is 4 there.
const SUM: u8 = 1;
const PRODUCT: u8 = 2;
const POWER: u8 = 3;
const MINUS: u8 = 4;
const ATOM: u8 = 5;

pub struct Writer<'a> {
    pub at: &'a dyn Fn(CellId) -> Spot,
    pub names: &'a [&'a str],
    /// The tab the formula is on. Its own cells need no tab name.
    pub here: usize,
    /// The cells to add wherever a formula uses this one.
    pub plus: &'a dyn Fn(CellId) -> Vec<Spot>,
    pub refs: Refs<'a>,
    /// How many cells have been written so far.
    pub seen: Cell<usize>,
}

impl Writer<'_> {
    pub fn text(&self, e: &Expr) -> String {
        self.part(e, 0)
    }

    /// Whether the next `n` cells are held in place: all of them, or none.
    fn next(&self, n: usize) -> bool {
        let from = self.seen.replace(self.seen.get() + n);
        match self.refs {
            Refs::Plain => false,
            Refs::Held(h) | Refs::From(_, h) => n > 0 && h[from..from + n].iter().all(|x| *x),
        }
    }

    pub fn cell(&self, c: CellId) -> String {
        let held = self.next(1);
        self.spot((self.at)(c), held)
    }

    fn spot(&self, s: Spot, held: bool) -> String {
        format!("{}{}", self.tab(s), self.local(s, held))
    }

    fn tab(&self, s: Spot) -> String {
        if s.sheet == self.here { String::new() } else { format!("{}!", self.names[s.sheet]) }
    }

    fn local(&self, s: Spot, held: bool) -> String {
        match self.refs {
            _ if held => s.fixed(),
            Refs::From(o, _) => format!("R[{}]C[{}]", i64::from(s.row) - i64::from(o.row), i32::from(s.col) - i32::from(o.col)),
            _ => s.cell(),
        }
    }

    /// `a:b` when the cells are neighbours in one row or column.
    pub fn range(&self, cells: &[CellId]) -> Option<String> {
        if cells.iter().any(|&c| !(self.plus)(c).is_empty()) {
            return None;
        }
        let mut at: Vec<Spot> = cells.iter().map(|&c| (self.at)(c)).collect();
        at.sort_by_key(|s| (s.row, s.col));
        let next = |down: u32, across: u16| at.windows(2).all(|w| (w[0].sheet, w[0].row + down, w[0].col + across) == (w[1].sheet, w[1].row, w[1].col));
        if !next(1, 0) && !next(0, 1) {
            return None;
        }
        let (a, b) = (at.first()?, at.last()?);
        let held = self.next(cells.len());
        Some(format!("{}{}:{}", self.tab(*a), self.local(*a, held), self.local(*b, held)))
    }

    /// One range, or the cells one by one.
    fn list(&self, cells: &[CellId]) -> String {
        self.range(cells).unwrap_or_else(|| cells.iter().map(|&c| self.cell(c)).collect::<Vec<_>>().join(","))
    }

    /// The formula, in brackets unless it holds together at least as tightly as `need`.
    fn part(&self, e: &Expr, need: u8) -> String {
        let (text, holds) = match e {
            Expr::Num(x) if !x.is_finite() => ("NA()".into(), ATOM),
            Expr::Num(x) if *x < 0.0 => (number(*x), MINUS),
            Expr::Num(x) => (number(*x), ATOM),
            Expr::Cell(c) => {
                let more = (self.plus)(*c);
                let holds = if more.is_empty() { ATOM } else { SUM };
                // What the tables vary is one cell for the whole model, so it is held.
                let more = more.into_iter().map(|s| format!("+{}", self.spot(s, !matches!(self.refs, Refs::Plain))));
                (self.cell(*c) + &more.collect::<String>(), holds)
            }
            Expr::Neg(a) => (format!("-{}", self.part(a, ATOM)), MINUS),
            Expr::Exp(a) => (format!("EXP({})", self.text(a)), ATOM),
            Expr::Sum(v) => self.sum(v),
            Expr::IfGt(v) => (format!("IF({}>{},{},{})", self.part(&v[0], SUM), self.part(&v[1], SUM), self.text(&v[2]), self.text(&v[3])), ATOM),
            Expr::IfErr(a, b) => (format!("IFERROR({},{})", self.text(a), self.text(b)), ATOM),
            // Function 16 is PERCENTILE.INC; option 6 leaves errors out. It takes one range.
            Expr::Quantile(q, v) if !v.is_empty() => {
                let range = self.range(v).expect("a quantile is taken over neighbouring cells");
                (format!("_xlfn.AGGREGATE(16,6,{range},{})", number(*q)), ATOM)
            }
            Expr::Quantile(..) => ("NA()".into(), ATOM),
            Expr::Mean(v) if v.is_empty() => ("NA()".into(), ATOM),
            // Function 1 is AVERAGE.
            Expr::Mean(v) => (format!("_xlfn.AGGREGATE(1,6,{})", self.list(v)), ATOM),
            Expr::SumProduct(a, b) => {
                let ranges = (self.range(a), self.range(b));
                let (Some(a), Some(b)) = ranges else { panic!("pairs are multiplied over neighbouring cells") };
                (format!("SUMPRODUCT({a},{b})"), ATOM)
            }
            Expr::Lookup(x, keys, values) => {
                let x = self.text(x);
                let ranges = (self.range(keys), self.range(values));
                let (Some(keys), Some(values)) = ranges else { panic!("a table is read from neighbouring cells") };
                (format!("LOOKUP({x},{keys},{values})"), ATOM)
            }
            Expr::Irr(v, guess) => {
                let range = self.range(v).expect("a return is taken over neighbouring cells");
                (format!("IRR({range},{})", self.text(guess)), ATOM)
            }
            // Nothing added is nothing to read.
            Expr::Bin(BinOp::Add | BinOp::Sub, a, b) if nothing(b) => return self.part(a, need),
            Expr::Bin(BinOp::Add, a, b) if nothing(a) => return self.part(b, need),
            Expr::Bin(BinOp::Sub, a, b) if nothing(a) => return self.part(&Expr::Neg(b.clone()), need),
            Expr::Bin(op, a, b) => match op {
                BinOp::Add => (format!("{}{}", self.part(a, SUM), self.plus(b)), SUM),
                BinOp::Sub => (format!("{}-{}", self.part(a, SUM), self.tight(b, PRODUCT)), SUM),
                BinOp::Mul => (format!("{}*{}", self.part(a, PRODUCT), self.tight(b, PRODUCT)), PRODUCT),
                BinOp::Div => (format!("{}/{}", self.part(a, PRODUCT), self.tight(b, POWER)), PRODUCT),
                BinOp::Pow => (format!("{}^{}", self.part(a, ATOM), self.part(b, ATOM)), POWER),
                BinOp::Min => (format!("MIN({},{})", self.text(a), self.text(b)), ATOM),
                BinOp::Max => (format!("MAX({},{})", self.text(a), self.text(b)), ATOM),
            },
        };
        if holds < need { format!("({text})") } else { text }
    }

    /// Like `part`, for what follows a sign: two signs in a row are hard to read.
    fn tight(&self, e: &Expr, need: u8) -> String {
        let text = self.part(e, need);
        if text.starts_with('-') { format!("({text})") } else { text }
    }

    fn plus(&self, e: &Expr) -> String {
        match e {
            Expr::Neg(a) => format!("-{}", self.tight(a, PRODUCT)),
            Expr::Num(x) if *x < 0.0 => number(*x),
            _ => format!("+{}", self.tight(e, SUM)),
        }
    }

    fn sum(&self, all: &[Expr]) -> (String, u8) {
        let v: Vec<&Expr> = all.iter().filter(|e| !nothing(e)).collect();
        let cells: Option<Vec<CellId>> = v.iter().map(|e| if let Expr::Cell(c) = *e { Some(*c) } else { None }).collect();
        if let Some(range) = cells.filter(|c| c.len() > 2).and_then(|c| self.range(&c)) {
            return (format!("SUM({range})"), ATOM);
        }
        match v.as_slice() {
            [] => ("0".into(), ATOM),
            [e] => (self.part(e, SUM), SUM),
            [first, rest @ ..] => (self.part(first, SUM) + &rest.iter().map(|e| self.plus(e)).collect::<String>(), SUM),
        }
    }
}

fn nothing(e: &Expr) -> bool {
    match e {
        Expr::Num(x) => *x == 0.0,
        Expr::Sum(v) => v.iter().all(nothing),
        Expr::Bin(BinOp::Add | BinOp::Sub, a, b) => nothing(a) && nothing(b),
        _ => false,
    }
}

/// The shortest text that reads back as the same number.
fn number(x: f64) -> String {
    if x == 0.0 || (1e-7..1e15).contains(&x.abs()) { format!("{x}") } else { format!("{x:E}") }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tieout_engine::{Builder, Meta, Unit};

    #[test]
    fn brackets_appear_only_where_the_meaning_needs_them() {
        let mut b = Builder::new();
        let mut cell = |k: &str| b.input(Meta::new(k, k, Unit::Number), 1.0);
        let c = ["a", "b", "c", "d"].map(&mut cell);
        let [x, y, z, w] = c.map(Expr::from);
        let at = |id: CellId| Spot { sheet: usize::from(id == c[3]), row: id.index() as u32, col: 1 };
        let out = Writer { at: &at, names: &["Here", "There"], here: 0, plus: &|_| vec![], refs: Refs::Plain, seen: Cell::new(0) };
        for (e, want) in [
            (x.clone() * (Expr::Num(1.0) + y.clone()), "B1*(1+B2)"),
            (x.clone() - (y.clone() - z.clone()), "B1-(B2-B3)"),
            (x.clone() + (y.clone() - z.clone()), "B1+B2-B3"),
            (x.clone() / (y.clone() * z.clone()), "B1/(B2*B3)"),
            (x.clone() * y.clone() / z.clone(), "B1*B2/B3"),
            (x.clone() + -y.clone(), "B1-B2"),
            (x.clone() * -y.clone(), "B1*(-B2)"),
            (-(x.clone() + y.clone()), "-(B1+B2)"),
            (Expr::Bin(BinOp::Pow, Box::new(-x.clone()), Box::new(Expr::Num(2.0))), "(-B1)^2"),
            (-Expr::Bin(BinOp::Pow, Box::new(x.clone()), Box::new(Expr::Num(2.0))), "-(B1^2)"),
            (x.clone() + Expr::Num(-0.5), "B1-0.5"),
            (Expr::Sum(vec![x.clone(), y.clone(), z.clone()]), "SUM(B1:B3)"),
            (Expr::Sum(vec![x.clone(), z.clone(), -y.clone()]), "B1+B3-B2"),
            (x.clone() - Expr::Sum(vec![y.clone(), -z.clone()]), "B1-(B2-B3)"),
            (w.clone() * x.clone(), "There!B4*B1"),
            (Expr::Num(1e-9), "1E-9"),
            (x.clone() + Expr::Num(0.0) - Expr::Num(0.0), "B1"),
            (Expr::Sum(vec![x.clone(), Expr::Num(0.0), y.clone()]), "B1+B2"),
            (Expr::Num(0.0) - x.clone(), "-B1"),
            (x.clone() + (Expr::Num(0.0) + Expr::Num(0.0)), "B1"),
            (Expr::Num(f64::NAN), "NA()"),
            (Expr::Mean(vec![c[0], c[1], c[2]]), "_xlfn.AGGREGATE(1,6,B1:B3)"),
            (Expr::Mean(vec![c[0], c[2]]), "_xlfn.AGGREGATE(1,6,B1,B3)"),
            (Expr::SumProduct(vec![c[0], c[1]], vec![c[1], c[2]]), "SUMPRODUCT(B1:B2,B2:B3)"),
            (Expr::Irr(vec![c[0], c[1], c[2]], Box::new(w.clone())), "IRR(B1:B3,There!B4)"),
            (Expr::Lookup(Box::new(w.clone()), vec![c[0], c[1]], vec![c[1], c[2]]), "LOOKUP(There!B4,B1:B2,B2:B3)"),
        ] {
            assert_eq!(out.text(&e), want);
        }
        // What the sensitivity tables vary goes with the cell it is added to.
        let more = |id: CellId| if id == c[1] { vec![Spot { sheet: 0, row: 8, col: 1 }] } else { vec![] };
        let out = Writer { plus: &more, seen: Cell::new(0), ..out };
        assert_eq!(out.text(&(x.clone() * y.clone())), "B1*(B2+B9)");
        assert_eq!(out.text(&(x.clone() - y.clone())), "B1-(B2+B9)");
        assert_eq!(out.text(&Expr::Sum(vec![x, y.clone(), z.clone()])), "B1+B2+B9+B3");
        // Tables on two tabs may vary the same one.
        let both = |id: CellId| if id == c[1] { vec![Spot { sheet: 0, row: 8, col: 1 }, Spot { sheet: 1, row: 4, col: 1 }] } else { vec![] };
        assert_eq!(Writer { plus: &both, seen: Cell::new(0), ..out }.text(&(z * y)), "B3*(B2+B9+There!B5)");
    }

    #[test]
    fn a_held_cell_has_dollars_and_two_copies_of_a_formula_read_the_same() {
        let mut b = Builder::new();
        let mut cell = |k: &str| b.input(Meta::new(k, k, Unit::Number), 1.0);
        let c = ["a", "b", "c", "d", "e"].map(&mut cell);
        // a is on its own in B1. The others stand side by side in row 2, from C on.
        let at = |id: CellId| if id == c[0] { Spot { sheet: 0, row: 0, col: 1 } } else { Spot { sheet: 0, row: 1, col: 1 + id.index() as u16 } };
        let write = |e: &Expr, refs: Refs| Writer { at: &at, names: &["Here"], here: 0, plus: &|_| vec![], refs, seen: Cell::new(0) }.text(e);
        let (one, two) = (c[1] * (1.0 + Expr::from(c[0])), c[2] * (1.0 + Expr::from(c[0])));
        assert_eq!(write(&one, Refs::Held(&[false, true])), "C2*(1+$B$1)");
        let from = |col: u16| Spot { sheet: 0, row: 4, col };
        assert_eq!(write(&one, Refs::From(from(2), &[false, true])), write(&two, Refs::From(from(3), &[false, true])));
        assert_ne!(write(&one, Refs::From(from(2), &[false, false])), write(&two, Refs::From(from(3), &[false, false])));
        assert_eq!((shape(&one), reads(&one)), (shape(&two), vec![c[1], c[0]]));
        assert_ne!(shape(&one), shape(&(c[1] * (2.0 + Expr::from(c[0])))));
        let total = Expr::Sum(vec![c[1].into(), c[2].into(), c[3].into()]) * Expr::from(c[0]);
        assert_eq!(write(&total, Refs::Held(&[true, true, true, false])), "SUM($C$2:$E$2)*B1");
    }

    #[test]
    fn columns_past_z_have_two_letters() {
        assert_eq!([0, 25, 26, 701, 702].map(letters), ["A", "Z", "AA", "ZZ", "AAA"].map(String::from));
    }
}
