//! A formula graph with incremental evaluation.
//!
//! Formulas are written once, as [`Expr`] trees. [`Builder::build`] orders them and
//! compiles them to a flat tape, so that the same definition drives live edits,
//! exact gradients, goal seek, tracing and spreadsheet export.
//!
//! The engine knows nothing about finance or about the screen.

mod adjoint;
mod build;
mod expr;
mod model;
mod solve;
mod sweep;
mod tape;

pub use build::{BuildError, Builder, Cell, Kind, Meta, Unit};
pub use expr::{BinOp, CellId, Expr, exp, if_err, if_gt, irr, lookup, max, mean, min, pow, quantile, sum, sum_product};
pub use model::{Model, State};
pub use solve::SolveError;
pub use sweep::Sweep;
