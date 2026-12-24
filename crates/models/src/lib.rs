//! Linked company models, built from filings and market data as one formula graph.
//!
//! No network and no drawing here. Historical figures enter as filed cells with their
//! sources attached; assumptions enter as inputs whose notes say how each default was
//! set; everything else is a formula that can be traced, exported and re-solved.

mod analysis;
mod capital;
mod company;
mod comps;
pub mod dcf;
mod export;
mod forecast;
mod history;
mod layout;
mod lbo;
mod merger;
mod party;
mod range;

pub use analysis::{Bar, Implied};
pub use company::{Book, CompanyModel, Keys, ModelError, Options, Source};
pub use export::ExportError;
pub use layout::{Row, Sheet, SheetId, Style};
pub use party::{Figures, Party, Year};
pub use range::Range;
