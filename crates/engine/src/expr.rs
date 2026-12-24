use std::ops::{Add, Div, Mul, Neg, Sub};

/// Handle to one cell of a model.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct CellId(pub(crate) u32);

impl CellId {
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Min,
    Max,
    Pow,
}

/// A formula. NaN is the error value: it always propagates and is never hidden
/// by `min`, `max` or a comparison. Dividing by zero gives NaN. Only `IfErr` and
/// `Quantile` look past an error, for statistics over figures that may be missing.
#[derive(Clone, Debug)]
pub enum Expr {
    Num(f64),
    Cell(CellId),
    Neg(Box<Expr>),
    Exp(Box<Expr>),
    Bin(BinOp, Box<Expr>, Box<Expr>),
    Sum(Vec<Expr>),
    /// `if a > b then c else d`
    IfGt(Box<[Expr; 4]>),
    /// The first, or the second when the first is an error.
    IfErr(Box<Expr>, Box<Expr>),
    /// The share of the way from the lowest to the highest of the cells that are not
    /// errors, interpolated as spreadsheets do (PERCENTILE.INC).
    Quantile(f64, Vec<CellId>),
}

impl Expr {
    /// Calls `f` for every cell the formula mentions, in reading order.
    pub fn for_each_cell(&self, f: &mut impl FnMut(CellId)) {
        match self {
            Expr::Num(_) => {}
            Expr::Cell(c) => f(*c),
            Expr::Neg(a) | Expr::Exp(a) => a.for_each_cell(f),
            Expr::Bin(_, a, b) | Expr::IfErr(a, b) => {
                a.for_each_cell(f);
                b.for_each_cell(f);
            }
            Expr::Sum(v) => v.iter().for_each(|e| e.for_each_cell(f)),
            Expr::IfGt(v) => v.iter().for_each(|e| e.for_each_cell(f)),
            Expr::Quantile(_, v) => v.iter().for_each(|c| f(*c)),
        }
    }
}

impl From<f64> for Expr {
    fn from(v: f64) -> Self {
        Expr::Num(v)
    }
}
impl From<CellId> for Expr {
    fn from(c: CellId) -> Self {
        Expr::Cell(c)
    }
}

fn bin(op: BinOp, a: impl Into<Expr>, b: impl Into<Expr>) -> Expr {
    Expr::Bin(op, Box::new(a.into()), Box::new(b.into()))
}

macro_rules! operators {
    ($($tr:ident $f:ident $op:ident),*) => {$(
        impl<T: Into<Expr>> $tr<T> for Expr {
            type Output = Expr;
            fn $f(self, o: T) -> Expr { bin(BinOp::$op, self, o) }
        }
        impl<T: Into<Expr>> $tr<T> for CellId {
            type Output = Expr;
            fn $f(self, o: T) -> Expr { bin(BinOp::$op, self, o) }
        }
        impl $tr<Expr> for f64 {
            type Output = Expr;
            fn $f(self, o: Expr) -> Expr { bin(BinOp::$op, self, o) }
        }
        impl $tr<CellId> for f64 {
            type Output = Expr;
            fn $f(self, o: CellId) -> Expr { bin(BinOp::$op, self, o) }
        }
    )*};
}
operators!(Add add Add, Sub sub Sub, Mul mul Mul, Div div Div);

impl Neg for Expr {
    type Output = Expr;
    fn neg(self) -> Expr {
        Expr::Neg(Box::new(self))
    }
}
impl Neg for CellId {
    type Output = Expr;
    fn neg(self) -> Expr {
        Expr::Neg(Box::new(self.into()))
    }
}

pub fn min(a: impl Into<Expr>, b: impl Into<Expr>) -> Expr {
    bin(BinOp::Min, a, b)
}
pub fn max(a: impl Into<Expr>, b: impl Into<Expr>) -> Expr {
    bin(BinOp::Max, a, b)
}
pub fn pow(a: impl Into<Expr>, b: impl Into<Expr>) -> Expr {
    bin(BinOp::Pow, a, b)
}
pub fn exp(a: impl Into<Expr>) -> Expr {
    Expr::Exp(Box::new(a.into()))
}
pub fn sum(items: impl IntoIterator<Item = Expr>) -> Expr {
    Expr::Sum(items.into_iter().collect())
}
/// `if a > b then yes else no`
pub fn if_gt(a: impl Into<Expr>, b: impl Into<Expr>, yes: impl Into<Expr>, no: impl Into<Expr>) -> Expr {
    Expr::IfGt(Box::new([a.into(), b.into(), yes.into(), no.into()]))
}
/// `a`, or `b` when `a` is an error.
pub fn if_err(a: impl Into<Expr>, b: impl Into<Expr>) -> Expr {
    Expr::IfErr(Box::new(a.into()), Box::new(b.into()))
}
/// The `q` quantile, from 0 to 1, of the cells that are not errors.
pub fn quantile(q: f64, of: impl IntoIterator<Item = CellId>) -> Expr {
    Expr::Quantile(q, of.into_iter().collect())
}
