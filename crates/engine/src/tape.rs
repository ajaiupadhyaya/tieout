use crate::expr::{BinOp, CellId, Expr, if_err, sum};

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Op {
    Copy,
    Neg,
    Exp,
    Add,
    Sub,
    Mul,
    Div,
    Min,
    Max,
    Pow,
    IfGt,
    IfErr,
    /// Over the `b` registers from `a` on, at the quantile held in `c`.
    Quantile,
    /// Over the `b` registers from `a` on. An error if `c` is one.
    Irr,
}

/// One plus the yearly return on `flows`: the root of Σ flow × x^-t. In the logarithm of x the
/// sum falls and is convex, so Newton's steps from the left of the root never overshoot it.
fn growth_of(flows: &[f64]) -> f64 {
    let Some((&first, back)) = flows.split_first() else { return f64::NAN };
    let total: f64 = back.iter().sum();
    if !(first < 0.0 && total > 0.0 && back.iter().all(|x| *x >= 0.0) && total.is_finite()) {
        return f64::NAN;
    }
    let ratio = total / -first;
    let mut x = ratio.min(ratio.powf(1.0 / back.len() as f64));
    for _ in 0..200 {
        let (mut worth, mut late) = (0.0, 0.0);
        for (t, c) in (1..).zip(back) {
            let now = c / x.powi(t);
            worth += now;
            late += f64::from(t) * now;
        }
        let step = (worth / -first).powf(worth / late);
        x *= step;
        if (step - 1.0).abs() < 1e-15 {
            break;
        }
    }
    x
}

/// Where a quantile falls among the figures that are not errors: the two registers
/// it lies between, and how far along.
fn order_statistics(r: &[f64], from: usize, n: usize, q: f64) -> Option<(usize, usize, f64)> {
    let mut v: Vec<usize> = (from..from + n).filter(|&i| !r[i].is_nan()).collect();
    v.sort_by(|&a, &b| r[a].total_cmp(&r[b]));
    let at = q * v.len().checked_sub(1)? as f64;
    let low = at.floor() as usize;
    Some((v[low], v[(low + 1).min(v.len() - 1)], at - low as f64))
}

/// One instruction. Operands and result are register indices.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Ins {
    pub op: Op,
    pub a: u32,
    pub b: u32,
    pub c: u32,
    pub d: u32,
    pub out: u32,
}

impl Ins {
    #[inline(always)]
    pub fn run(&self, r: &mut [f64]) {
        if self.op == Op::Quantile {
            let at = order_statistics(r, self.a as usize, self.b as usize, r[self.c as usize]);
            r[self.out as usize] = at.map_or(f64::NAN, |(lo, hi, w)| r[lo] + w * (r[hi] - r[lo]));
            return;
        }
        if self.op == Op::Irr {
            let from = self.a as usize;
            r[self.out as usize] = if r[self.c as usize].is_nan() { f64::NAN } else { growth_of(&r[from..from + self.b as usize]) - 1.0 };
            return;
        }
        let a = r[self.a as usize];
        let b = r[self.b as usize];
        r[self.out as usize] = match self.op {
            Op::Copy => a,
            Op::Neg => -a,
            Op::Exp => a.exp(),
            Op::Add => a + b,
            Op::Sub => a - b,
            Op::Mul => a * b,
            Op::Div => {
                if b == 0.0 {
                    f64::NAN
                } else {
                    a / b
                }
            }
            Op::Min => {
                if a.is_nan() || a <= b { a } else { b }
            }
            Op::Max => {
                if a.is_nan() || a >= b { a } else { b }
            }
            Op::Pow => a.powf(b),
            Op::IfGt => {
                if a.is_nan() || b.is_nan() {
                    f64::NAN
                } else if a > b {
                    r[self.c as usize]
                } else {
                    r[self.d as usize]
                }
            }
            Op::IfErr => {
                if a.is_nan() { b } else { a }
            }
            Op::Quantile | Op::Irr => unreachable!("handled above"),
        };
    }

    /// Pushes the result's adjoint back to the operands. `r` holds values, `g` adjoints.
    #[inline]
    pub fn pull(&self, r: &[f64], g: &mut [f64]) {
        let o = g[self.out as usize];
        if o == 0.0 {
            return;
        }
        if self.op == Op::Quantile {
            if let Some((lo, hi, w)) = order_statistics(r, self.a as usize, self.b as usize, r[self.c as usize]) {
                g[lo] += o * (1.0 - w);
                g[hi] += o * w;
            }
            return;
        }
        if self.op == Op::Irr {
            let (from, x) = (self.a as usize, 1.0 + r[self.out as usize]);
            let flows = &r[from..from + self.b as usize];
            let late: f64 = (0..).zip(flows).map(|(t, c)| f64::from(t) * c / x.powi(t + 1)).sum();
            for (t, i) in (0..).zip(from..from + flows.len()) {
                g[i] += o / x.powi(t) / late;
            }
            return;
        }
        let (ia, ib) = (self.a as usize, self.b as usize);
        let (a, b) = (r[ia], r[ib]);
        match self.op {
            Op::Copy => g[ia] += o,
            Op::Neg => g[ia] -= o,
            Op::Exp => g[ia] += o * a.exp(),
            Op::Add => {
                g[ia] += o;
                g[ib] += o;
            }
            Op::Sub => {
                g[ia] += o;
                g[ib] -= o;
            }
            Op::Mul => {
                g[ia] += o * b;
                g[ib] += o * a;
            }
            Op::Div => {
                g[ia] += o / b;
                g[ib] -= o * a / (b * b);
            }
            Op::Min => g[if a <= b { ia } else { ib }] += o,
            Op::Max => g[if a >= b { ia } else { ib }] += o,
            Op::Pow => {
                g[ia] += o * b * a.powf(b - 1.0);
                if a > 0.0 {
                    g[ib] += o * a.powf(b) * a.ln();
                }
            }
            Op::IfGt => g[if a > b { self.c } else { self.d } as usize] += o,
            Op::IfErr => g[if a.is_nan() { ib } else { ia }] += o,
            Op::Quantile | Op::Irr => unreachable!("handled above"),
        }
    }
}

/// Assigns registers: cells first, then constants and temporaries as they appear.
/// Every temporary gets its own register so the reverse pass can read it.
pub(crate) struct Compiler {
    pub regs: Vec<f64>,
    pub code: Vec<Ins>,
}

impl Compiler {
    pub fn slot(&mut self, v: f64) -> u32 {
        self.regs.push(v);
        (self.regs.len() - 1) as u32
    }

    /// Compiles `e` so that its value ends in register `out`.
    pub fn compile_into(&mut self, e: &Expr, out: u32) {
        let from = self.code.len();
        let r = self.operand(e);
        if self.code.len() > from && self.code.last().unwrap().out == r {
            self.code.last_mut().unwrap().out = out;
        } else {
            self.push(Op::Copy, [r, r, r, r], out);
        }
    }

    fn push(&mut self, op: Op, [a, b, c, d]: [u32; 4], out: u32) {
        self.code.push(Ins { op, a, b, c, d, out });
    }

    fn operand(&mut self, e: &Expr) -> u32 {
        let (op, args) = match e {
            Expr::Num(v) => return self.slot(*v),
            Expr::Cell(c) => return c.0,
            Expr::Neg(a) => {
                let a = self.operand(a);
                (Op::Neg, [a; 4])
            }
            Expr::Exp(a) => {
                let a = self.operand(a);
                (Op::Exp, [a; 4])
            }
            Expr::Bin(op, a, b) => {
                let (a, b) = (self.operand(a), self.operand(b));
                let op = match op {
                    BinOp::Add => Op::Add,
                    BinOp::Sub => Op::Sub,
                    BinOp::Mul => Op::Mul,
                    BinOp::Div => Op::Div,
                    BinOp::Min => Op::Min,
                    BinOp::Max => Op::Max,
                    BinOp::Pow => Op::Pow,
                };
                (op, [a, b, a, a])
            }
            Expr::Sum(v) => {
                let Some((first, rest)) = v.split_first() else { return self.slot(0.0) };
                let mut acc = self.operand(first);
                for e in rest {
                    let b = self.operand(e);
                    let out = self.slot(0.0);
                    self.push(Op::Add, [acc, b, acc, acc], out);
                    acc = out;
                }
                return acc;
            }
            Expr::IfGt(v) => {
                let r = [0, 1, 2, 3].map(|i| self.operand(&v[i]));
                (Op::IfGt, r)
            }
            Expr::IfErr(a, b) => {
                let (a, b) = (self.operand(a), self.operand(b));
                (Op::IfErr, [a, b, a, a])
            }
            // These three are short for formulas the tape already runs.
            Expr::Mean(v) => {
                let of = |f: fn(CellId) -> Expr| sum(v.iter().map(|&c| if_err(f(c), 0.0)));
                return self.operand(&(of(Expr::from) / of(|c| c * 0.0 + 1.0)));
            }
            Expr::SumProduct(a, b) => return self.operand(&sum(a.iter().zip(b).map(|(&a, &b)| a * b))),
            Expr::Lookup(x, keys, values) => {
                let x = self.operand(x);
                let mut found = values[0].0;
                for (k, v) in keys.iter().zip(values).skip(1) {
                    let out = self.slot(0.0);
                    self.push(Op::IfGt, [k.0, x, found, v.0], out);
                    found = out;
                }
                return found;
            }
            Expr::Quantile(q, v) => {
                let q = self.slot(*q);
                let from = self.side_by_side(v);
                (Op::Quantile, [from, v.len() as u32, q, q])
            }
            Expr::Irr(v, guess) => {
                let guess = self.operand(guess);
                let from = self.side_by_side(v);
                (Op::Irr, [from, v.len() as u32, guess, guess])
            }
        };
        let out = self.slot(0.0);
        self.push(op, args, out);
        out
    }

    /// Copies cells to neighbouring registers, for an instruction that reads a run of them.
    fn side_by_side(&mut self, cells: &[CellId]) -> u32 {
        let from = self.regs.len() as u32;
        self.regs.resize(self.regs.len() + cells.len(), 0.0);
        for (i, c) in (from..).zip(cells) {
            self.push(Op::Copy, [c.0; 4], i);
        }
        from
    }
}
