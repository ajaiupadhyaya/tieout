use crate::build::{Loop, Step};
use crate::expr::CellId;
use crate::model::{Model, State};

impl Model {
    /// The local slope of `output` with respect to every cell, in one backward
    /// pass, including through solved loops. At a kink (`min`, `max`, `if`) this
    /// is the slope of the branch in use.
    pub fn gradient(&self, s: &State, output: CellId) -> Vec<f64> {
        let mut g = vec![0.0; s.regs.len()];
        let mut scratch = vec![];
        g[output.index()] = 1.0;
        for step in self.steps.iter().rev() {
            match step {
                Step::Cell { code, .. } => {
                    self.code[code.clone()].iter().rev().for_each(|i| i.pull(&s.regs, &mut g))
                }
                Step::Loop(l) if l.cells.iter().any(|&c| g[c as usize] != 0.0) => {
                    self.pull_loop(l, s, &mut g, &mut scratch)
                }
                Step::Loop(_) => {}
            }
        }
        g.truncate(self.cells.len());
        g
    }

    /// A loop solves t = F(t, x), so its adjoint solves λ = b + F_tᵀ λ, where b is
    /// what later cells ask of the loop. Solved by the same kind of iteration.
    fn pull_loop(&self, l: &Loop, s: &State, g: &mut [f64], scratch: &mut Vec<f64>) {
        let asked: Vec<f64> = l.cells.iter().map(|&c| g[c as usize]).collect();
        let base: Vec<f64> = l.tears.iter().map(|t| g[t.0 as usize]).collect();
        let mut lambda = base.clone();
        let code = &self.code[l.body.start..l.next.end];
        let sweep = |lambda: &[f64], g: &mut [f64]| {
            for (&c, &a) in l.cells.iter().zip(&asked) {
                g[c as usize] = a;
            }
            for (&(t, next, _), &v) in l.tears.iter().zip(lambda) {
                g[t as usize] = 0.0;
                g[next as usize] = v;
            }
            code.iter().rev().for_each(|i| i.pull(&s.regs, g));
        };
        for _ in 0..400 {
            scratch.clear();
            scratch.resize(g.len(), 0.0);
            sweep(&lambda, scratch);
            let mut error = 0f64;
            for (k, &(t, ..)) in l.tears.iter().enumerate() {
                let new = base[k] + scratch[t as usize];
                error = error.max((new - lambda[k]).abs() / new.abs().max(1e-300));
                lambda[k] = new;
            }
            if error < 1e-14 {
                break;
            }
        }
        sweep(&lambda, g);
        for (k, &(t, ..)) in l.tears.iter().enumerate() {
            g[t as usize] = lambda[k];
        }
    }
}
