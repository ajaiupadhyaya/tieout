//! Filings and market data: fetch, cache, normalise, prove.
//!
//! Nothing here fills a gap silently. A figure that cannot be found is absent, and
//! every figure that is present says which filing it came from and by which rule.

mod facts;
mod industry;
mod line;
pub mod market;
mod normalize;
mod rules;
mod store;
mod tie;
pub mod yields;

pub use facts::{Company, Fact, FactRef, Facts, FilingRef, ParseError, filing_url};
pub use line::{Line, Section};
pub use normalize::{Col, Column, ColumnKind, How, Sourced, Statements, StatementsError, Template};
pub use store::{Fetched, Store, StoreError, contact_header, digest};
pub use tie::{Tie, TieKind, TieStatus};
