use std::collections::HashMap;
use std::ops::Range;

use crate::expr::{CellId, Expr};
use crate::model::Model;
use crate::tape::Compiler;

/// What a number means, so that screens and exports can format it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Unit {
    Money,
    Percent,
    Multiple,
    Shares,
    PerShare,
    Days,
    Number,
    /// A choice: one or zero.
    Switch,
    /// Days since 30 December 1899, as spreadsheets count them.
    Date,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// An assumption someone can change.
    Input,
    /// A reported or observed figure, with a source.
    Filed,
    Formula,
}

/// Everything about a cell except its value.
#[derive(Clone, Debug)]
pub struct Meta {
    pub key: String,
    pub label: String,
    pub unit: Unit,
    pub period: Option<String>,
    /// Where the number or the method comes from, in plain words.
    pub note: String,
}

impl Meta {
    pub fn new(key: impl Into<String>, label: impl Into<String>, unit: Unit) -> Self {
        Meta { key: key.into(), label: label.into(), unit, period: None, note: String::new() }
    }
    pub fn period(mut self, p: impl Into<String>) -> Self {
        self.period = Some(p.into());
        self
    }
    pub fn note(mut self, n: impl Into<String>) -> Self {
        self.note = n.into();
        self
    }
}

#[derive(Clone, Debug)]
pub struct Cell {
    pub key: String,
    pub label: String,
    pub unit: Unit,
    pub period: Option<String>,
    pub note: String,
    pub kind: Kind,
    pub expr: Expr,
    pub(crate) tear: Option<f64>,
}

impl Cell {
    /// Where a loop through this cell starts, if it is the one that closes a loop.
    pub fn loop_start(&self) -> Option<f64> {
        self.tear
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum BuildError {
    DuplicateKey(String),
    Undefined(String),
    UndeclaredLoop(Vec<String>),
}

impl std::fmt::Display for BuildError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            BuildError::DuplicateKey(k) => write!(f, "two cells are both called {k}"),
            BuildError::Undefined(k) => write!(f, "{k} was declared but never given a formula"),
            BuildError::UndeclaredLoop(k) => write!(f, "undeclared circular reference: {}", k.join(" → ")),
        }
    }
}
impl std::error::Error for BuildError {}

/// One unit of evaluation: a single cell, or a loop solved as a whole.
pub(crate) enum Step {
    Cell { cell: u32, code: Range<usize> },
    Loop(Loop),
}

pub(crate) struct Loop {
    pub cells: Vec<u32>,
    /// Instructions for every cell of the loop, given the guesses.
    pub body: Range<usize>,
    /// Instructions computing each guess's next value into a register of its own.
    pub next: Range<usize>,
    /// (cell, register of next value, starting guess)
    pub tears: Vec<(u32, u32, f64)>,
}

#[derive(Default)]
pub struct Builder {
    cells: Vec<Cell>,
    defined: Vec<bool>,
}

impl Builder {
    pub fn new() -> Self {
        Self::default()
    }

    fn push(&mut self, m: Meta, kind: Kind, expr: Expr, tear: Option<f64>, defined: bool) -> CellId {
        self.cells.push(Cell {
            key: m.key,
            label: m.label,
            unit: m.unit,
            period: m.period,
            note: m.note,
            kind,
            expr,
            tear,
        });
        self.defined.push(defined);
        CellId((self.cells.len() - 1) as u32)
    }

    pub fn input(&mut self, m: Meta, v: f64) -> CellId {
        self.push(m, Kind::Input, Expr::Num(v), None, true)
    }
    pub fn filed(&mut self, m: Meta, v: f64) -> CellId {
        self.push(m, Kind::Filed, Expr::Num(v), None, true)
    }
    pub fn formula(&mut self, m: Meta, e: impl Into<Expr>) -> CellId {
        self.push(m, Kind::Formula, e.into(), None, true)
    }
    /// A cell whose formula comes later through [`Builder::define`].
    pub fn forward(&mut self, m: Meta) -> CellId {
        self.push(m, Kind::Formula, Expr::Num(f64::NAN), None, false)
    }
    /// Like `forward`, but allowed to be part of a loop, which is then solved
    /// by iterating from `start`.
    pub fn tear(&mut self, m: Meta, start: f64) -> CellId {
        self.push(m, Kind::Formula, Expr::Num(f64::NAN), Some(start), false)
    }
    pub fn define(&mut self, c: CellId, e: impl Into<Expr>) {
        self.cells[c.index()].expr = e.into();
        self.defined[c.index()] = true;
    }
    pub fn cell(&self, c: CellId) -> &Cell {
        &self.cells[c.index()]
    }

    pub fn build(self) -> Result<Model, BuildError> {
        let n = self.cells.len();
        let mut by_key = HashMap::with_capacity(n);
        for (i, c) in self.cells.iter().enumerate() {
            if !self.defined[i] {
                return Err(BuildError::Undefined(c.key.clone()));
            }
            if by_key.insert(c.key.clone(), CellId(i as u32)).is_some() {
                return Err(BuildError::DuplicateKey(c.key.clone()));
            }
        }
        let deps: Vec<Vec<u32>> = self
            .cells
            .iter()
            .map(|c| {
                let mut v = vec![];
                c.expr.for_each_cell(&mut |d| v.push(d.0));
                v.sort_unstable();
                v.dedup();
                v
            })
            .collect();

        let mut comp = Compiler { regs: vec![0.0; n], code: vec![] };
        let mut steps = vec![];
        let mut step_of = vec![0u32; n];
        for group in strongly_connected(&deps) {
            let looped = group.len() > 1 || deps[group[0] as usize].contains(&group[0]);
            for &c in &group {
                step_of[c as usize] = steps.len() as u32;
            }
            if !looped {
                let from = comp.code.len();
                let cell = &self.cells[group[0] as usize];
                match (cell.kind, &cell.expr) {
                    // Constants live directly in their register.
                    (Kind::Input | Kind::Filed, Expr::Num(v)) => comp.regs[group[0] as usize] = *v,
                    _ => comp.compile_into(&cell.expr, group[0]),
                }
                steps.push(Step::Cell { cell: group[0], code: from..comp.code.len() });
                continue;
            }
            let names = || group.iter().map(|&c| self.cells[c as usize].key.clone()).collect();
            let (tears, body): (Vec<u32>, Vec<u32>) =
                group.iter().partition(|&&c| self.cells[c as usize].tear.is_some());
            let body = order_within(&body, &deps).ok_or_else(|| BuildError::UndeclaredLoop(names()))?;
            let from = comp.code.len();
            for &c in &body {
                comp.compile_into(&self.cells[c as usize].expr, c);
            }
            let mid = comp.code.len();
            let mut ends = vec![];
            for &t in &tears {
                let r = comp.slot(0.0);
                comp.compile_into(&self.cells[t as usize].expr, r);
                ends.push((t, r, self.cells[t as usize].tear.unwrap()));
            }
            steps.push(Step::Loop(Loop {
                cells: group.clone(),
                body: from..mid,
                next: mid..comp.code.len(),
                tears: ends,
            }));
        }

        let mut users = vec![vec![]; n];
        for (c, ds) in deps.iter().enumerate() {
            for &d in ds {
                if step_of[c] != step_of[d as usize] {
                    users[d as usize].push(step_of[c]);
                }
            }
        }
        for u in &mut users {
            u.sort_unstable();
            u.dedup();
        }
        Ok(Model { cells: self.cells, by_key, regs: comp.regs, code: comp.code, steps, users })
    }
}

/// Orders `nodes` so that each follows its dependencies, ignoring dependencies
/// outside the set. `None` if a cycle remains.
fn order_within(nodes: &[u32], deps: &[Vec<u32>]) -> Option<Vec<u32>> {
    let mut left: Vec<u32> = nodes.to_vec();
    left.sort_unstable();
    let mut out = Vec::with_capacity(left.len());
    while !left.is_empty() {
        let ready: Vec<u32> = left
            .iter()
            .copied()
            .filter(|&c| !deps[c as usize].iter().any(|d| left.binary_search(d).is_ok()))
            .collect();
        if ready.is_empty() {
            return None;
        }
        left.retain(|c| !ready.contains(c));
        out.extend(ready);
    }
    Some(out)
}

/// Tarjan's algorithm, iterative. Groups come out with dependencies first.
fn strongly_connected(deps: &[Vec<u32>]) -> Vec<Vec<u32>> {
    const NEW: u32 = u32::MAX;
    let n = deps.len();
    let (mut index, mut low) = (vec![NEW; n], vec![0u32; n]);
    let mut on_stack = vec![false; n];
    let (mut stack, mut work, mut out) = (vec![], vec![], vec![]);
    let mut counter = 0;
    for root in 0..n as u32 {
        if index[root as usize] != NEW {
            continue;
        }
        work.push((root, 0usize));
        while let Some(&mut (v, ref mut next)) = work.last_mut() {
            let i = v as usize;
            if *next == 0 {
                index[i] = counter;
                low[i] = counter;
                counter += 1;
                stack.push(v);
                on_stack[i] = true;
            }
            if let Some(&d) = deps[i].get(*next) {
                *next += 1;
                if index[d as usize] == NEW {
                    work.push((d, 0));
                } else if on_stack[d as usize] {
                    low[i] = low[i].min(index[d as usize]);
                }
                // `next` was 0 only on first entry; keep it above 0 from here on.
                continue;
            }
            work.pop();
            if let Some(&(p, _)) = work.last() {
                low[p as usize] = low[p as usize].min(low[i]);
            }
            if low[i] == index[i] {
                let at = stack.iter().rposition(|&c| c == v).unwrap();
                let group = stack.split_off(at);
                for &c in &group {
                    on_stack[c as usize] = false;
                }
                out.push(group);
            }
        }
    }
    out
}
