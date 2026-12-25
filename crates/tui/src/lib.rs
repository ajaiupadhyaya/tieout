//! The terminal app. Holds no finance: it edits, traces and draws a model.

mod app;
mod deals;
mod depth;
mod desk;
pub mod digits;
pub mod format;
mod run;
mod theme;
mod view;
mod words;

pub use app::{App, Failure, Opened, Plan, Settings, Source, Subject};
pub use run::run;
pub use theme::{Depth, Theme};
