use crate::expr::CellId;
use crate::model::{Model, State};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SolveError {
    /// No value of the input in the given range produces the target.
    NoSolution,
}

impl std::fmt::Display for SolveError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "no value in the allowed range reaches the target")
    }
}
impl std::error::Error for SolveError {}

impl Model {
    /// Finds the value of `input` in `[lo, hi]` that makes `output` equal `target`,
    /// leaving `s` untouched. Of several solutions, returns the one nearest the
    /// input's current value.
    pub fn goal_seek(
        &self,
        s: &State,
        input: CellId,
        output: CellId,
        target: f64,
        lo: f64,
        hi: f64,
    ) -> Result<f64, SolveError> {
        let mut t = s.clone();
        let mut miss = |x: f64| {
            self.set(&mut t, &[(input, x)]);
            self.get(&t, output) - target
        };
        const N: usize = 64;
        let now = self.get(s, input);
        let grid: Vec<(f64, f64)> = (0..=N)
            .map(|i| {
                let x = lo + (hi - lo) * i as f64 / N as f64;
                (x, miss(x))
            })
            .collect();
        let bracket = grid
            .windows(2)
            .filter(|w| w[0].1.is_finite() && w[1].1.is_finite() && (w[0].1 <= 0.0) != (w[1].1 <= 0.0))
            .min_by(|a, b| {
                let d = |w: &[(f64, f64)]| ((w[0].0 + w[1].0) / 2.0 - now).abs();
                d(a).total_cmp(&d(b))
            })
            .ok_or(SolveError::NoSolution)?;
        let ((mut a, mut fa), (mut b, mut fb)) = (bracket[0], bracket[1]);
        // Bisection with a secant step whenever that lands inside the bracket.
        for i in 0..200 {
            let tiny = 1e-15 * a.abs().max(b.abs()).max(1e-3);
            if (b - a).abs() <= tiny || fa == 0.0 || fb == 0.0 {
                break;
            }
            let secant = a - fa * (b - a) / (fb - fa);
            let x = if i % 3 != 2 && secant > a && secant < b { secant } else { (a + b) / 2.0 };
            let fx = miss(x);
            if fx.is_nan() {
                return Err(SolveError::NoSolution);
            }
            if (fx <= 0.0) == (fa <= 0.0) {
                (a, fa) = (x, fx);
            } else {
                (b, fb) = (x, fx);
            }
        }
        let (x, f) = if fa.abs() <= fb.abs() { (a, fa) } else { (b, fb) };
        // A jump over the target is a sign change without a solution.
        if f.abs() > 1e-6 * target.abs().max(1.0) {
            return Err(SolveError::NoSolution);
        }
        Ok(x)
    }
}
