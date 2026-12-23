# Tieout Milestones 1–2 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:executing-plans. Steps use checkbox (`- [ ]`) syntax.

**Goal:** A native terminal app that turns a US company's SEC filings into tied-out statements, a linked forecast and a DCF, with every number traceable.

**Architecture:** `engine` holds a formula graph compiled to a flat tape; `data` fetches, caches and normalises; `models` builds one graph per company; `tui` draws state and sends edits; `tieout` is the binary.

**Tech stack:** Rust 1.93 (`rust-toolchain.toml` = 1.93, edition 2024), ratatui 0.30, crossterm, ureq 3, serde_json (arbitrary_precision), rust_decimal, chrono, flate2, zip, calamine, rust_xlsxwriter.

**Spec:** `docs/superpowers/specs/2026-12-23-tieout-design.md`

## Global constraints

- Real data only. A gap is shown as "n/a", never as zero.
- Every historical value carries tag, form, accession and filing date.
- Engine has no finance or screen code; `models` has no network or drawing.
- An undeclared loop is a build error. A loop that fails to converge is an error, not a value.
- *Tied* and *mapped* are separate. "Other" lines never make a statement count as tied. Flag "other" above 5%.
- Banks, REITs, insurers: reported lines only, no valuation.
- SEC contact string: stored locally, sent only to `sec.gov` hosts, never logged or cached.
- No placeholder screens. Motion under 200 ms, can be disabled. Color is never the only signal.
- Targets: edit < 1 ms, frame < 16 ms, start from cache < 200 ms. Measure, then report.
- Terminal growth default 2.5%, never above the risk-free rate.

## Review focus

1. A company that never reports a line (no inventory, no R&D): the model still builds, and the line is absent rather than zero.
2. Loss-making company (Ford FY2025): tax, payout ratio, coverage and growth defaults stay sane.
3. Discount rate at or below terminal growth after a user nudge: value shows as an error, not negative or infinite.
4. Offline, or a source returns 403 or garbage: the app uses the cache or says exactly which source failed.
5. Terminal resized below 100×30: a plain message, no panic, and the terminal is restored on exit or crash.

## Tasks

### Task 1: Formula engine

**Files:** `crates/engine/src/{lib,expr,build,tape,adjoint,solve}.rs`, `crates/engine/tests/engine.rs`

**Produces:**
```rust
pub struct CellId(pub u32);
pub enum Unit { Money, Percent, Multiple, Shares, PerShare, Days, Number }
pub enum Kind { Input, Filed, Formula }
pub struct Cell { pub key: String, pub label: String, pub period: Option<u16>, pub unit: Unit, pub kind: Kind, pub expr: Expr, pub note: String }
impl Builder { fn input(..)->CellId; fn filed(..)->CellId; fn formula(..)->CellId;
               fn tear(key,label,period,unit,start:f64)->CellId; fn close(tear:CellId, expr:Expr); fn build(self)->Result<Model,BuildError> }
impl Model { fn state(&self)->State; fn set(&self,&mut State,CellId,f64)->Vec<CellId>; fn get(&self,&State,CellId)->f64;
             fn gradient(&self,&State,CellId)->Vec<f64>; fn goal_seek(&self,&State,input,output,target,lo,hi)->Result<f64,SolveError>;
             fn precedents(CellId)->Vec<CellId>; fn status(&self,&State)->Vec<LoopError> }
```
- [ ] Tests first, named for what they pin: `edit_equals_full_recompute` (random graphs, random edits), `edit_reports_only_changed_cells`, `undeclared_loop_is_build_error`, `declared_loop_matches_closed_form` (interest on average cash, 1e-10), `divergent_loop_is_error_and_nan`, `gradient_matches_bumps_including_loops` (1e-6 relative), `goal_seek_finds_root_or_says_no_root`.
- [ ] Run, see them fail; implement; run, see them pass.

### Task 2: SEC facts and provenance

**Files:** `crates/data/src/{lib,http,cache,sec,facts}.rs`, tests with trimmed real filings in `crates/data/tests/`

**Produces:** `Store` (cache + fetch, `offline` switch), `Company { cik, ticker, name, sic, facts }`, `Fact { tag, start, end, val: Decimal, unit, form, fy, fp, filed, accn }`, `Facts::annual(tag, end)`, `ytd(tag, end)`, `instant(tag, end)`, `as_of(date)`.
- [ ] Tests: `latest_filing_wins`, `as_of_ignores_later_filings`, `quarter_and_year_durations_not_confused`, `contact_only_sent_to_sec`, `offline_uses_cache`, `http_403_names_the_source`.

### Task 3: Normaliser and tie-out

**Files:** `crates/data/src/{rules,normalize,tie}.rs`, `crates/data/tests/eighteen.rs`

**Produces:** `Statements { years: Vec<Period>, ytd, prior_ytd, latest_balance, lines: BTreeMap<Line, Vec<Option<Sourced>>>, ties: Vec<TieCheck>, template }`, `Sourced { value, rule, facts }`.
- [ ] Operating income order: tag; revenue less total costs, removing interest when costs include it; components; else n/a. Never pre-tax plus interest alone.
- [ ] Tests over all 18 companies: `balance_sheets_tie_from_components`, `cash_flow_ties`, `operating_income_matches_tag_where_both_exist`, `alphabet_operating_income_is_129_039`, `bank_and_reit_get_reported_template`, `missing_inventory_is_absent_not_zero`.

### Task 4: Market inputs

**Files:** `crates/data/src/{market,damodaran,french,industry}.rs`

**Produces:** `MarketInputs { price, price_date, risk_free, erp, beta_regression, beta_industry, spread_table, factors }`, each `Sourced` or a stated failure.
- [ ] Tests: regression recovers a known beta; spread table lookup at boundaries; each parser on saved real files; a missing source leaves a named gap.

### Task 5: Company model

**Files:** `crates/models/src/{lib,company,forecast,capital,dcf,reverse,cases}.rs`

**Produces:** `CompanyModel { model, layout, years, ... }`, `build(&Statements, &MarketInputs, &Options) -> Result<CompanyModel, ModelError>`.
- [ ] Tests on every industrial company in the set: `balance_sheet_balances_every_year`, `cash_rolls`, `identities_survive_random_edits`, `loss_maker_has_sane_defaults`, `wacc_below_growth_is_error`, `four_methods_agree` (constant leverage set-up), `matches_published_two_stage_example` (Damodaran `fcff2st.xls`), `reverse_dcf_round_trips`.

### Task 6: Independent check

**Files:** `crates/models/src/export.rs`, `checks/verify.py`
- [ ] Plain workbook export with live formulas. A separate Python program recalculates it and also computes the DCF by hand-written code from raw inputs. Both must match the engine to 1e-9 relative.

### Task 7: Terminal app

**Files:** `crates/tui/src/{app,theme,digits,grid,trace,command,anim,screens/*}.rs`, `crates/tieout/src/main.rs`
- [ ] Screens: Filings, Forecast, Capital, Value. Nudge, type-in edit, trace walk, command bar, help, undo and redo, cases and comparison, export.
- [ ] CLI: `tieout [TICKER]`, `tieout statements|dcf TICKER --json`, `tieout export TICKER`, `--offline`.
- [ ] Tests drive the app with key events against an in-memory terminal: nudge changes the headline, trace reaches an accession number, small terminal shows a message, undo restores exactly.

### Task 8: Snapshots, measurement, README

- [ ] Six offline snapshots, `cargo bench`-style timing program, README with measured results.
- [ ] Whole-project review by a fresh reviewer, then one fix pass.
