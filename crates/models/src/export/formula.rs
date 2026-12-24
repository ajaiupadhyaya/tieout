//! A formula of the model as spreadsheet text, with brackets only where they are needed.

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
    /// A cell to add wherever a formula uses this one.
    pub plus: &'a dyn Fn(CellId) -> Option<Spot>,
}

impl Writer<'_> {
    pub fn text(&self, e: &Expr) -> String {
        self.part(e, 0)
    }

    pub fn cell(&self, c: CellId) -> String {
        self.spot((self.at)(c))
    }

    fn spot(&self, s: Spot) -> String {
        if s.sheet == self.here { s.cell() } else { format!("{}!{}", self.names[s.sheet], s.cell()) }
    }

    /// `a:b` when the cells are neighbours in one row or column.
    fn range(&self, cells: &[CellId]) -> Option<String> {
        if cells.iter().any(|&c| (self.plus)(c).is_some()) {
            return None;
        }
        let mut at: Vec<Spot> = cells.iter().map(|&c| (self.at)(c)).collect();
        at.sort_by_key(|s| (s.row, s.col));
        let next = |down: u32, across: u16| at.windows(2).all(|w| (w[0].sheet, w[0].row + down, w[0].col + across) == (w[1].sheet, w[1].row, w[1].col));
        if !next(1, 0) && !next(0, 1) {
            return None;
        }
        let (a, b) = (at.first()?, at.last()?);
        let tab = if a.sheet == self.here { String::new() } else { format!("{}!", self.names[a.sheet]) };
        Some(format!("{tab}{}:{}", a.cell(), b.cell()))
    }

    /// The formula, in brackets unless it holds together at least as tightly as `need`.
    fn part(&self, e: &Expr, need: u8) -> String {
        let (text, holds) = match e {
            Expr::Num(x) if !x.is_finite() => ("NA()".into(), ATOM),
            Expr::Num(x) if *x < 0.0 => (number(*x), MINUS),
            Expr::Num(x) => (number(*x), ATOM),
            Expr::Cell(c) => match (self.plus)(*c) {
                Some(more) => (format!("{}+{}", self.cell(*c), self.spot(more)), SUM),
                None => (self.cell(*c), ATOM),
            },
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

    fn sum(&self, v: &[Expr]) -> (String, u8) {
        let cells: Option<Vec<CellId>> = v.iter().map(|e| if let Expr::Cell(c) = e { Some(*c) } else { None }).collect();
        if let Some(range) = cells.filter(|c| c.len() > 2).and_then(|c| self.range(&c)) {
            return (format!("SUM({range})"), ATOM);
        }
        match v {
            [] => ("0".into(), ATOM),
            [e] => (self.part(e, SUM), SUM),
            [first, rest @ ..] => (self.part(first, SUM) + &rest.iter().map(|e| self.plus(e)).collect::<String>(), SUM),
        }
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
        let out = Writer { at: &at, names: &["Here", "There"], here: 0, plus: &|_| None };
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
            (Expr::Num(f64::NAN), "NA()"),
        ] {
            assert_eq!(out.text(&e), want);
        }
        // What the sensitivity tables vary goes with the cell it is added to.
        let more = |id: CellId| (id == c[1]).then_some(Spot { sheet: 0, row: 8, col: 1 });
        let out = Writer { plus: &more, ..out };
        assert_eq!(out.text(&(x.clone() * y.clone())), "B1*(B2+B9)");
        assert_eq!(out.text(&(x.clone() - y.clone())), "B1-(B2+B9)");
        assert_eq!(out.text(&Expr::Sum(vec![x, y, z])), "B1+B2+B9+B3");
    }

    #[test]
    fn columns_past_z_have_two_letters() {
        assert_eq!([0, 25, 26, 701, 702].map(letters), ["A", "Z", "AA", "ZZ", "AAA"].map(String::from));
    }
}
