//! Linked company models, built from filings and market data as one formula graph.
//!
//! No network and no drawing here. Historical figures enter as filed cells with their
//! sources attached; assumptions enter as inputs whose notes say how each default was
//! set; everything else is a formula that can be traced, exported and re-solved.

mod analysis;
mod bank;
mod capital;
mod company;
mod comps;
mod credit;
pub mod dcf;
mod export;
mod forecast;
mod history;
mod hindcast;
mod layout;
mod lbo;
mod merger;
mod options;
mod party;
mod range;
mod risk;

pub use analysis::{Bar, Implied};
pub use bank::excess_income;
pub use company::{Book, CompanyModel, Keys, ModelError, Options, Source};
pub use credit::{altman_z, altman_z2};
pub use export::ExportError;
pub use hindcast::{Errors, Hindcast, Horizon, Point, Trio, Vintage, fiscal_year};
pub use layout::{Row, Sheet, SheetId, Style};
pub use options::{Choice, Choices, Lattice, Priced};
pub use party::{Figures, Party, Year};
pub use range::Range;
pub use risk::{Simulation, Spread, normal, spread_of};
