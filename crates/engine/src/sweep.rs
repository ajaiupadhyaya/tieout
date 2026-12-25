use std::ops::Range;
use std::sync::Mutex;

use crate::build::Step;
use crate::expr::CellId;
use crate::model::{LOOP_LIMIT, LOOP_TOLERANCE, Model, State};
use crate::tape::{Ins, Op};

/// Scenarios evaluated by one instruction.
const LANES: usize = 8;
type Lane = [f64; LANES];
/// Scenarios a core takes at a time.
const BLOCK: usize = 256;

enum Part {
    Straight(Range<usize>),
    Loop { code: Range<usize>, tears: Vec<(u32, u32, f64)>, cells: Vec<u32> },
}

/// The part of a model that lies between some inputs and some outputs, laid out to
/// run many scenarios at once.
pub struct Sweep {
    code: Vec<Ins>,
    parts: Vec<Part>,
    /// Where each register used here is held in the model's state.
    from: Vec<u32>,
    inputs: Vec<u32>,
    outputs: Vec<u32>,
}

fn registers(i: &mut Ins, mut f: impl FnMut(&mut u32)) {
    if matches!(i.op, Op::Quantile | Op::Irr) {
        // `b` is a count, and the run starting at `a` is written by the copies before it.
        for r in [&mut i.a, &mut i.c, &mut i.out] {
            f(r);
        }
        i.d = i.c;
    } else {
        for r in [&mut i.a, &mut i.b, &mut i.c, &mut i.d, &mut i.out] {
            f(r);
        }
    }
}

impl Model {
    /// Prepares to vary `inputs` and read `outputs`.
    ///
    /// # Panics
    /// If an input is a formula.
    pub fn sweep(&self, inputs: &[CellId], outputs: &[CellId]) -> Sweep {
        let cells_of = |step: &Step| match step {
            Step::Cell { cell, .. } => vec![*cell],
            Step::Loop(l) => l.cells.clone(),
        };
        let mut reached = vec![false; self.steps.len()];
        for &c in inputs {
            assert!(self.cell(c).kind != crate::Kind::Formula, "{} is a formula", self.cell(c).key);
            self.users[c.index()].iter().for_each(|&u| reached[u as usize] = true);
        }
        for (i, step) in self.steps.iter().enumerate() {
            if reached[i] {
                cells_of(step).iter().flat_map(|&c| &self.users[c as usize]).for_each(|&u| reached[u as usize] = true);
            }
        }
        let mut wanted = vec![false; self.cells.len()];
        outputs.iter().for_each(|c| wanted[c.index()] = true);
        let mut kept = vec![];
        for (i, step) in self.steps.iter().enumerate().rev() {
            let cells = cells_of(step);
            if reached[i] && cells.iter().any(|&c| wanted[c as usize]) {
                cells.iter().flat_map(|&c| self.precedents(CellId(c))).for_each(|c| wanted[c.index()] = true);
                kept.push(step);
            }
        }

        let (mut code, mut parts) = (vec![], vec![]);
        for step in kept.into_iter().rev() {
            let start = code.len();
            match step {
                Step::Cell { code: c, .. } => {
                    code.extend_from_slice(&self.code[c.clone()]);
                    match parts.last_mut() {
                        Some(Part::Straight(r)) => r.end = code.len(),
                        _ => parts.push(Part::Straight(start..code.len())),
                    }
                }
                Step::Loop(l) => {
                    code.extend_from_slice(&self.code[l.body.start..l.next.end]);
                    parts.push(Part::Loop { code: start..code.len(), tears: l.tears.clone(), cells: l.cells.clone() });
                }
            }
        }

        // Only the registers used here, packed together, so that they stay in the fastest cache.
        const UNUSED: u32 = u32::MAX;
        let mut place = vec![UNUSED; self.regs.len()];
        let mut mark = |r: u32| place[r as usize] = 0;
        inputs.iter().chain(outputs).for_each(|c| mark(c.0));
        for i in &mut code {
            registers(i, |r| mark(*r));
        }
        for p in &parts {
            if let Part::Loop { tears, cells, .. } = p {
                tears.iter().flat_map(|t| [t.0, t.1]).for_each(&mut mark);
                cells.iter().copied().for_each(&mut mark);
            }
        }
        let mut from = vec![];
        for (r, p) in place.iter_mut().enumerate().filter(|(_, p)| **p != UNUSED) {
            *p = from.len() as u32;
            from.push(r as u32);
        }
        let at = |r: &mut u32| *r = place[*r as usize];
        code.iter_mut().for_each(|i| registers(i, at));
        for p in &mut parts {
            if let Part::Loop { tears, cells, .. } = p {
                tears.iter_mut().flat_map(|t| [&mut t.0, &mut t.1]).for_each(at);
                cells.iter_mut().for_each(at);
            }
        }
        let places = |cells: &[CellId]| cells.iter().map(|c| place[c.index()]).collect();
        Sweep { inputs: places(inputs), outputs: places(outputs), code, parts, from }
    }
}

#[inline(always)]
fn each(r: &mut [Lane], i: &Ins, f: impl Fn(f64, f64) -> f64) {
    let (a, b) = (r[i.a as usize], r[i.b as usize]);
    let out = &mut r[i.out as usize];
    for l in 0..LANES {
        out[l] = f(a[l], b[l]);
    }
}

/// The same arithmetic as [`Ins::run`], for every lane.
fn execute(code: &[Ins], r: &mut [Lane], scratch: &mut Vec<f64>) {
    for i in code {
        match i.op {
            Op::Copy => r[i.out as usize] = r[i.a as usize],
            Op::Neg => each(r, i, |a, _| -a),
            Op::Exp => each(r, i, |a, _| a.exp()),
            Op::Add => each(r, i, |a, b| a + b),
            Op::Sub => each(r, i, |a, b| a - b),
            Op::Mul => each(r, i, |a, b| a * b),
            Op::Div => each(r, i, |a, b| if b == 0.0 { f64::NAN } else { a / b }),
            Op::Min => each(r, i, |a, b| if a.is_nan() || a <= b { a } else { b }),
            Op::Max => each(r, i, |a, b| if a.is_nan() || a >= b { a } else { b }),
            Op::Pow => each(r, i, |a, b| a.powf(b)),
            Op::IfErr => each(r, i, |a, b| if a.is_nan() { b } else { a }),
            Op::IfGt => {
                let [a, b, c, d] = [i.a, i.b, i.c, i.d].map(|x| r[x as usize]);
                let out = &mut r[i.out as usize];
                for l in 0..LANES {
                    let chosen = if a[l] > b[l] { c[l] } else { d[l] };
                    out[l] = if a[l].is_nan() || b[l].is_nan() { f64::NAN } else { chosen };
                }
            }
            Op::Quantile | Op::Irr => {
                for l in 0..LANES {
                    // The figures, then the quantile or the guess, as the scalar instruction finds them.
                    scratch.clear();
                    scratch.extend(r[i.a as usize..][..i.b as usize].iter().map(|v| v[l]));
                    scratch.push(r[i.c as usize][l]);
                    scratch.push(0.0);
                    let n = i.b;
                    Ins { op: i.op, a: 0, b: n, c: n, d: n, out: n + 1 }.run(scratch);
                    r[i.out as usize][l] = scratch[n as usize + 1];
                }
            }
        }
    }
}

/// [`Model::set`]'s fixed-point iteration. A lane that has settled, or failed, keeps its
/// guesses while the others go on, so its last digits do not depend on its neighbours.
fn solve(code: &[Ins], tears: &[(u32, u32, f64)], cells: &[u32], r: &mut [Lane], scratch: &mut Vec<f64>) {
    for &(t, _, start) in tears {
        r[t as usize] = [start; LANES];
    }
    let (mut settled, mut failed) = ([false; LANES], [false; LANES]);
    let mut last = [f64::INFINITY; LANES];
    for pass in 0..=LOOP_LIMIT {
        execute(code, r, scratch);
        if (0..LANES).all(|l| settled[l] || failed[l]) {
            break;
        }
        for l in 0..LANES {
            if settled[l] || failed[l] {
                continue;
            }
            // The scalar loop needs one more pass after settling, within its limit.
            if pass + 1 >= LOOP_LIMIT {
                failed[l] = true;
                continue;
            }
            let mut error = 0f64;
            for &(t, next, _) in tears {
                let (old, new) = (r[t as usize][l], r[next as usize][l]);
                let e = (new - old).abs() / new.abs().max(old.abs()).max(1.0);
                error = if e.is_nan() { f64::INFINITY } else { error.max(e) };
                r[t as usize][l] = new;
            }
            failed[l] = error == f64::INFINITY;
            settled[l] = error <= LOOP_TOLERANCE || (error < 1e-12 && error >= last[l]);
            last[l] = error;
        }
    }
    for l in (0..LANES).filter(|&l| failed[l]) {
        for &c in cells {
            r[c as usize][l] = f64::NAN;
        }
    }
}

impl Sweep {
    /// The outputs of every trial, trial by trial, on every core. `fill` writes the inputs
    /// of one trial. It must depend on nothing but the trial's number: then neither does the result.
    pub fn run(&self, s: &State, trials: usize, fill: impl Fn(usize, &mut [f64]) + Sync) -> Vec<f64> {
        self.run_on(std::thread::available_parallelism().map_or(1, |n| n.get()), s, trials, fill)
    }

    /// [`Sweep::run`] on a given number of threads.
    pub fn run_on(&self, threads: usize, s: &State, trials: usize, fill: impl Fn(usize, &mut [f64]) + Sync) -> Vec<f64> {
        let outputs = self.outputs.len();
        if outputs == 0 {
            return vec![];
        }
        let mut found = vec![0.0; trials * outputs];
        let blocks = Mutex::new(found.chunks_mut(BLOCK * outputs).enumerate());
        let work = || {
            let mut r: Vec<Lane> = self.from.iter().map(|&i| [s.regs[i as usize]; LANES]).collect();
            let mut x = vec![0.0; self.inputs.len()];
            let mut scratch = vec![];
            loop {
                let next = blocks.lock().unwrap().next();
                let Some((block, rows)) = next else { break };
                for (group, rows) in rows.chunks_mut(LANES * outputs).enumerate() {
                    for l in 0..rows.len() / outputs {
                        fill(block * BLOCK + group * LANES + l, &mut x);
                        self.inputs.iter().zip(&x).for_each(|(&i, &v)| r[i as usize][l] = v);
                    }
                    for p in &self.parts {
                        match p {
                            Part::Straight(c) => execute(&self.code[c.clone()], &mut r, &mut scratch),
                            Part::Loop { code, tears, cells } => solve(&self.code[code.clone()], tears, cells, &mut r, &mut scratch),
                        }
                    }
                    for (l, row) in rows.chunks_mut(outputs).enumerate() {
                        self.outputs.iter().zip(row).for_each(|(&o, v)| *v = r[o as usize][l]);
                    }
                }
            }
        };
        std::thread::scope(|scope| {
            for _ in 1..threads.min(trials.div_ceil(BLOCK)).max(1) {
                scope.spawn(work);
            }
            work();
        });
        found
    }

    /// Instructions run for each group of scenarios, counting a loop's once.
    pub fn instructions(&self) -> usize {
        self.code.len()
    }
}
