//! Linked company models, built from filings and market data as one formula graph.
//!
//! No network and no drawing here. Historical figures enter as filed cells with their
//! sources attached; assumptions enter as inputs whose notes say how each default was
//! set; everything else is a formula that can be traced, exported and re-solved.

mod analysis;
mod bank;
mod capital;
mod cases;
mod checks;
mod company;
mod comps;
mod credit;
pub mod dcf;
mod export;
mod forecast;
mod grids;
mod history;
mod hindcast;
mod layout;
pub mod learned;
mod lbo;
mod limits;
mod merger;
mod options;
mod party;
mod range;
mod readback;
mod rest;
mod risk;
mod timing;

pub use analysis::{Answer, Bar, Implied};
pub use bank::excess_income;
pub use cases::Case;
pub use checks::{Area, Check, Found, Outcome, Test};
pub use company::{Book, CompanyModel, Defaults, Keys, ModelError, Options, Source};
pub use credit::{ALTMAN_Z, ALTMAN_Z2, weighted};
pub use export::ExportError;
pub use grids::{Axis, Down, Grid};
pub use hindcast::{Errors, Hindcast, Horizon, Point, Trio, Vintage, fiscal_year};
pub use layout::{Row, Sheet, SheetId, Style};
pub use limits::limits;
pub use options::{Choice, Choices, Lattice, Priced};
pub use party::{Figures, Party, SoFar, Year};
pub use range::Range;
pub use readback::{Apart, Asks, Audit, Change, ReadError, Refusal, Returned, Rewritten, Taken};
pub use rest::Rest;
pub use risk::{Simulation, Spread, normal, spread_of};
pub use timing::from_serial;
