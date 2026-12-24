use std::collections::HashMap;

use crate::build::{Cell, Kind, Loop, Step};
use crate::expr::CellId;
use crate::tape::{Compiler, Ins};

pub(crate) const LOOP_LIMIT: usize = 400;
pub(crate) const LOOP_TOLERANCE: f64 = 1e-14;

/// The compiled, immutable model. Values live in [`State`], so many scenarios
/// can share one model.
pub struct Model {
    pub(crate) cells: Vec<Cell>,
    pub(crate) by_key: HashMap<String, CellId>,
    pub(crate) regs: Vec<f64>,
    pub(crate) code: Vec<Ins>,
    pub(crate) steps: Vec<Step>,
    /// For each cell, the later steps that read it.
    pub(crate) users: Vec<Vec<u32>>,
}

#[derive(Clone)]
pub struct State {
    pub(crate) regs: Vec<f64>,
}

impl Model {
    pub fn len(&self) -> usize {
        self.cells.len()
    }
    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }
    pub fn instructions(&self) -> usize {
        self.code.len()
    }
    pub fn ids(&self) -> impl DoubleEndedIterator<Item = CellId> + use<> {
        (0..self.cells.len() as u32).map(CellId)
    }
    pub fn cell(&self, c: CellId) -> &Cell {
        &self.cells[c.index()]
    }
    pub fn find(&self, key: &str) -> Option<CellId> {
        self.by_key.get(key).copied()
    }
    /// Cells this one reads directly, in reading order, without repeats.
    pub fn precedents(&self, c: CellId) -> Vec<CellId> {
        let mut v = vec![];
        self.cell(c).expr.for_each_cell(&mut |d| {
            if !v.contains(&d) {
                v.push(d)
            }
        });
        v
    }

    /// The cells of every loop, in the order they were made. Loops come in the order they are solved.
    pub fn loops(&self) -> Vec<Vec<CellId>> {
        let mut out = vec![];
        for step in &self.steps {
            if let Step::Loop(l) = step {
                let mut cells: Vec<CellId> = l.cells.iter().map(|&c| CellId(c)).collect();
                cells.sort_unstable();
                out.push(cells);
            }
        }
        out
    }

    /// A loop worked through by hand, `n` times over: what each of its cells comes to in each pass,
    /// in the order given. A pass takes the cells that close the loop from the pass before, and the
    /// first takes them from where they start. All other cells are as they are in `s`.
    pub fn passes(&self, s: &State, cells: &[CellId], n: usize) -> Vec<Vec<f64>> {
        let mut c = Compiler { regs: s.regs.clone(), code: vec![] };
        let (closing, body): (Vec<CellId>, Vec<CellId>) = cells.iter().partition(|&&c| self.cell(c).loop_start().is_some());
        for id in body {
            c.compile_into(&self.cell(id).expr, id.0);
        }
        let closing: Vec<(CellId, u32)> = closing
            .into_iter()
            .map(|id| {
                c.regs[id.index()] = self.cell(id).loop_start().expect("it was chosen for that");
                let next = c.slot(0.0);
                c.compile_into(&self.cell(id).expr, next);
                (id, next)
            })
            .collect();
        let mut out = vec![];
        for _ in 0..n {
            for i in &c.code {
                i.run(&mut c.regs);
            }
            for &(id, next) in &closing {
                c.regs[id.index()] = c.regs[next as usize];
            }
            out.push(cells.iter().map(|c0| c.regs[c0.index()]).collect());
        }
        out
    }

    /// A fully evaluated state with every input at its starting value.
    pub fn state(&self) -> State {
        let mut s = State { regs: self.regs.clone() };
        for step in &self.steps {
            self.run(step, &mut s.regs);
        }
        s
    }

    #[inline]
    pub fn get(&self, s: &State, c: CellId) -> f64 {
        s.regs[c.index()]
    }

    /// Changes inputs and recomputes only what depends on them. Returns every
    /// cell whose value changed. The result depends only on the inputs, never on
    /// the order of edits that led to them.
    ///
    /// # Panics
    /// If a cell is a formula.
    pub fn set(&self, s: &mut State, edits: &[(CellId, f64)]) -> Vec<CellId> {
        let mut changed = vec![];
        let mut dirty = vec![0u64; self.steps.len().div_ceil(64)];
        let mut first = dirty.len();
        let mark = |dirty: &mut [u64], first: &mut usize, c: CellId| {
            for &u in &self.users[c.index()] {
                dirty[u as usize / 64] |= 1 << (u % 64);
                *first = (*first).min(u as usize / 64);
            }
        };
        for &(c, v) in edits {
            assert!(self.cell(c).kind != Kind::Formula, "{} is a formula", self.cell(c).key);
            if s.regs[c.index()].to_bits() != v.to_bits() {
                s.regs[c.index()] = v;
                changed.push(c);
                mark(&mut dirty, &mut first, c);
            }
        }
        let mut before = vec![];
        let mut word = first;
        while word < dirty.len() {
            if dirty[word] == 0 {
                word += 1;
                continue;
            }
            let bit = dirty[word].trailing_zeros();
            dirty[word] &= dirty[word] - 1;
            let step = &self.steps[word * 64 + bit as usize];
            let single;
            let cells: &[u32] = match step {
                Step::Cell { cell, .. } => {
                    single = [*cell];
                    &single
                }
                Step::Loop(l) => &l.cells,
            };
            before.clear();
            before.extend(cells.iter().map(|&c| s.regs[c as usize]));
            self.run(step, &mut s.regs);
            for (&c, old) in cells.iter().zip(&before) {
                if s.regs[c as usize].to_bits() != old.to_bits() {
                    changed.push(CellId(c));
                    mark(&mut dirty, &mut word, CellId(c));
                }
            }
        }
        changed
    }

    #[inline]
    fn run(&self, step: &Step, r: &mut [f64]) {
        match step {
            Step::Cell { code, .. } => self.code[code.clone()].iter().for_each(|i| i.run(r)),
            Step::Loop(l) => self.solve(l, r),
        }
    }

    /// Fixed-point iteration, always from the declared start so that results do
    /// not depend on history. Every cell of a loop that fails becomes NaN.
    fn solve(&self, l: &Loop, r: &mut [f64]) {
        for &(t, _, start) in &l.tears {
            r[t as usize] = start;
        }
        let mut settled = false;
        let mut last = f64::INFINITY;
        for _ in 0..LOOP_LIMIT {
            for i in &self.code[l.body.start..l.next.end] {
                i.run(r);
            }
            if settled {
                return;
            }
            let mut error = 0f64;
            for &(t, next, _) in &l.tears {
                let (old, new) = (r[t as usize], r[next as usize]);
                let e = (new - old).abs() / new.abs().max(old.abs()).max(1.0);
                error = if e.is_nan() { f64::INFINITY } else { error.max(e) };
                r[t as usize] = new;
            }
            if error == f64::INFINITY {
                break;
            }
            // Rounding can leave a last-digit cycle; accept it once progress stops.
            settled = error <= LOOP_TOLERANCE || (error < 1e-12 && error >= last);
            last = error;
        }
        for &c in &l.cells {
            r[c as usize] = f64::NAN;
        }
    }

    /// Keys of the loops that have no solution at the current inputs.
    pub fn loop_errors(&self, s: &State) -> Vec<String> {
        self.steps
            .iter()
            .filter_map(|step| match step {
                Step::Loop(l) if s.regs[l.tears[0].0 as usize].is_nan() => {
                    Some(self.cells[l.tears[0].0 as usize].key.clone())
                }
                _ => None,
            })
            .collect()
    }
}
