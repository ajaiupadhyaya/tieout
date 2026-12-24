# Tieout Depth Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add a credit model, bank valuation, simulation, real options and a hindcast to the company model.

**Architecture:** Whatever is a formula goes into the company's own graph, so tracing, cases, undo and Excel export work unchanged: all of credit, all of the bank model, and the inputs of simulation and options. Simulation runs the same compiled tape over eight scenarios at a time on every core. The option lattice and the hindcast are calculated outside the graph from its figures, like the range of values. Banks get their own statement lines, forecast and valuation, but fill the same `Keys`, so the Value and Capital screens, cases and goal seek work for them too.

**Tech Stack:** Rust 2024, standard-library threads, ratatui 0.30; Python with openpyxl for the independent check.

**Spec:** `docs/superpowers/specs/2026-12-23-tieout-design.md`, §6 models 8, 11, 12, 13, 14, §8, §9.

## Global Constraints

- Only real data. A figure that no source gives is missing (NaN), never zero.
- Edit under 1 ms, frame under 16 ms, 100,000 full-model trials under one second.
- Random numbers are seeded; the same seed gives the same result on any number of cores.
- The hindcast uses only what had been filed by each date. It is not a trading signal, and says so.
- Every model has a published worked example or a separate Python calculation.
- Insurers and REITs stay unsupported.
- Work stays on branch `depth`. Nothing is committed or pushed until the user asks.

## Decisions

- **Rating:** Damodaran's table of coverage, rating and spread ships in full, so the downside case can be rated offline.
- **Altman:** Z (1968) with market value, and Z″ (1995) with book value. Z is the one to read for manufacturers (SIC 2000–3999), Z″ for the rest.
- **Debt capacity:** the lower of 3.5 × EBITDA and the debt whose interest is covered at the BBB threshold, at the BBB rate.
- **Downside:** in the first year not yet half reported, revenue falls below plan by the worst yearly fall of the past ten years (10% to 30%) and margin by its worst yearly fall (3 to 15 points). Both recover in a straight line over three years. Buybacks stop, dividends continue, a quarter of capex is put off.
- **Recovery:** a company fails when EBITDA only just pays interest and three quarters of planned capex. A buyer pays 5 × that. After 5% costs: secured debt, then unsecured debt level with payables and leases, then owners. No cash is assumed to be left.
- **Banks:** net interest income and fees follow average assets, costs follow revenue, provisions follow loans at their ten-year average. Equity is held at the latest ratio of tangible equity to tangible assets, and what is left is paid out. Value = book + present value of excess returns; discounted distributions must give the same number.
- **Simulation:** each year's growth gets an independent shock and each year's margin a shock that fades (first-order autoregression), correlated as in the company's past; the discount rate moves by the standard error of beta. Standard deviations are inputs, capped at 15 points of growth and 10 of margin. The headline is the median. A value below zero counts as zero.
- **Options:** Cox–Ross–Rubinstein, 500 steps, exercise at any time. The underlying is the enterprise value; the cost of waiting is next year's free cash flow over that value; volatility is the shares' own over the past year, times the equity share.
- **Hindcast:** one forecast per past 10-K, from that filing's own data and Treasury yields of that day, against each later year as it was first reported, beside a forecast of no change. Profit errors are in points of revenue. It also counts how often the result fell inside the simulated 5–95% band.
- **Keys:** 9 Credit, 0 Risk, O Options, H Hindcast; `[` and `]` step through the screens. A narrow footer drops the names furthest from the open screen.

## Review Focus

1. A company without debt, with negative EBITDA or without current assets: credit shows n/a for what has no meaning, never a perfect score. (Task 3)
2. A bank whose filings lack total loans (WFC), preferred stock (MS, PNC) or fee income (SCHW): the model still builds, and says what it did. (Task 4, 5)
3. Simulation when the base case has no value, or when growth can exceed the discount rate: failed trials are counted and shown, not hidden. (Task 2)
4. A company with too short a history for a hindcast: the screen says so. (Task 7)
5. Volatility or price missing offline: options say what to type. (Task 6)

---

### Task 1: Sweeps

**Files:** Create `crates/engine/src/sweep.rs`. Test `crates/engine/tests/engine.rs`.

**Produces:** `Model::sweep(&self, inputs: &[CellId], outputs: &[CellId]) -> Sweep`; `Sweep::run(&self, s: &State, trials: usize, fill: impl Fn(usize, &mut [f64]) + Sync) -> Vec<f64>`, `outputs` values per trial, in trial order. Only steps between the inputs and outputs run.

- [x] Test: for a graph with a loop, a conditional, a quantile and an error, every lane equals `Model::set` on the same inputs to 1e-12, for trial counts 1, 7, 8, 9 and 1,000; a lane whose loop fails is NaN and leaves its neighbours alone.

### Task 2: Simulation

**Files:** Create `crates/models/src/risk.rs`. Modify `forecast.rs`, `history.rs`, `company.rs`, `layout.rs`. Test `crates/models/tests/depth.rs`.

**Produces:** inputs `RiskGrowth`, `RiskMargin`, `RiskKeep`, `RiskLink`, `RiskRate`, `RiskTerminal`; `CompanyModel::simulate(&self, &State, trials, seed) -> Simulation { values (sorted), failed, worthless, mean, sd, drivers: Vec<(&str, f64)> }`; `CompanyModel::simulate_cells(&self, &State, &[CellId], trials, seed)`.

- [x] Tests: normals have the right mean, sd and correlation; the same seed gives the same bits with 1 and 12 threads; zero sds return the base value in every trial; doubling sds widens the band; a base case without a value reports every trial failed.

### Task 3: Credit

**Files:** Create `crates/models/src/credit.rs`. Modify `crates/data/src/{line,rules}.rs` (retained earnings), `layout.rs`, `crates/tieout/src/load.rs`, `snapshots/market.json`.

- [x] Tests: capacity at exactly the BBB threshold leaves coverage equal to it; the waterfall pays out exactly its value; a downside of zero returns the plan's own EBITDA; no debt gives no coverage score of zero; negative EBITDA gives no capacity and no recovery.

### Task 4: Bank statements

**Files:** Modify `crates/data/src/{line,rules,normalize,tie}.rs`. Add fixtures BAC, WFC, GS, PNC, USB, SCHW. Test `crates/data/tests/banks.rs`.

- [x] Tests: `net interest income + fees − costs − provision = pre-tax` ties for all seven banks (JPM was already there) in the last year; JPM FY25 is 95,443 + 87,004 − 95,640 − 14,212 = 72,595; balance sheets tie; industrial companies' figures do not change.

### Task 5: Bank model

**Files:** Create `crates/models/src/bank.rs`. Modify `dcf.rs` (shared dilution), `company.rs`, `layout.rs`, `crates/data/src/market.rs` (levered industry beta).

- [x] Tests: Damodaran's Goldman Sachs example (May 2011) gives $86,068m; excess returns and discounted distributions agree to 1e-9 after random edits; the balance sheet balances; return on equity equal to its cost gives book value.

### Task 6: Real options

**Files:** Create `crates/models/src/options.rs`. Modify `crates/data/src/market.rs` (volatility).

**Produces:** `Lattice { value, rate, yield_, vol, years, steps, early }`, `Lattice::price(&self, exercise: impl Fn(f64) -> f64) -> Priced { value, now, frontier }`; `CompanyModel::options(&self, &State) -> Option<Outcome>` with expand, abandon, both and delay.

- [x] Tests: Damodaran's delay (1.019), Avonex (907) and Airbus ($40.09m) examples; Hull's five-step American put (4.49); early exercise never lowers a value; both together never exceed the sum.

### Task 7: Hindcast

**Files:** Create `crates/models/src/hindcast.rs`, `crates/data/src/yields.tsv`, `crates/data/src/yields.rs`.

- [x] Tests: no figure filed after the forecast's date reaches it (deleting all later facts changes nothing); the actual is the first-reported one; a perfect-growth synthetic company has zero revenue error; fewer than three years gives a reason.

### Task 8: Screens, commands, export and snapshot

**Files:** Create `crates/tui/src/depth.rs`. Modify `app.rs`, `view.rs`, `desk.rs`, `digits.rs`, `main.rs`, `load.rs`, `checks/verify.py`, `README.md`. Add the JPM snapshot.

- [x] Commands `credit`, `simulate`, `options`, `hindcast`, each with `--json`; `dcf JPM` works.
- [x] `verify.py` rebuilds credit and the bank model by hand and prices the options and a simulation of its own.
- [x] `examples/speed.rs` measures 100,000 trials.

## Changed While Building

- Damodaran's Ambev example is not used as a test: the book prices it on a five-step tree with a different drift. With that tree our code gives his figure, and at 500 steps it agrees with Black–Scholes instead.
- Banks have an extra shift for the capital ratio (`CapitalShift`), so cases can test a stricter regulator.
- The options sheet prices a new project beside the choices about the whole business, because waiting only means something for an investment that can be delayed.
- Futures worth nothing are counted in the text but not drawn, as one tall bar would flatten the rest of the chart.
- After an independent review: a loss without interest has no cover instead of the best rating; the hindcast uses the app's real default of ten years for fast growers and counts fiscal years from a known one; a downturn starts from the last filed balance sheet; months already filed are not shocked; the drivers' shares add up to the whole spread; two betas that disagree widen the discount rate.
