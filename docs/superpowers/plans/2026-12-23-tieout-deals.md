# Tieout Deals Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add trading comparables, a leveraged buyout, a merger model and a football field to every company model, live-linked to its forecast.

**Architecture:** Deal formulas are appended to the company's own graph, so one edit to growth moves the DCF, the buyout return and the merger together, and tracing, cases, undo and Excel export work unchanged. Another company enters as a `Party`: a small, serialisable summary taken from that company's own `CompanyModel`. Adding a peer or a target rebuilds the graph (milliseconds) and re-applies the user's edits by key.

**Tech Stack:** Rust 2024, ratatui 0.30, rust_xlsxwriter; Python with openpyxl for the independent check.

**Spec:** `docs/superpowers/specs/2026-12-23-tieout-design.md`, §6 models 7, 9, 10, 15, §7, §8, §9.

## Global Constraints

- Only real data. A figure that no source gives is missing (NaN), never zero.
- Edit under 1 ms, frame under 16 ms, start from cache under 200 ms.
- Forward SOFR and buyout spreads are approximations and say so on screen.
- Peers' forward figures come from Tieout's own default forecasts, not analysts, and say so.
- Loops are declared as tears and solved to tolerance. No figure is shown when a loop does not settle.
- Teal is an assumption; red is only for "does not tie" and errors. Works at 100×30, designed for 140×40.
- The SEC contact is never sent anywhere but sec.gov. Requests use a generic client name.
- Work stays on branch `deals`. Nothing is committed or pushed until the user asks.

## Decisions

- **Closing date** of a buyout or merger: the fiscal year end nearest to the price date (`k` = 0 or 1 forecast years ahead). "Year ahead" means forecast year `k`.
- **Hold:** five full years after closing. If the forecast is one year short, the last operating year is extended at terminal growth.
- **Buyout exit multiple** is the DCF's `ExitMultiple`: today's market multiple, without the premium paid. The return therefore does not reward overpaying, and the highest price for a target return has a closed form.
- **Interest limit:** 30% of EBITDA plus interest income (section 163(j) as restored to EBITDA for years from 2025); the excess carries forward. Losses: 80% rule. Losses from before the deal are not used.
- **Stock compensation** is a cash cost under private ownership.
- **Merger share count** is held at today's for both the stand-alone and the combined company.
- **Peers** are ranked by the longest shared SIC prefix, then by closeness of revenue; at most eight; banks, insurers and REITs are left out.

## Review Focus

1. A target whose earnings or book equity are negative: multiples read n/a, statistics skip them, accretion still calculates. (Task 3, Task 5)
2. Peers or a target that cannot be loaded, offline or mid-download: the screen says which and why, the rest works, quitting is immediate. (Task 6, Task 7)
3. A buyer and target with different fiscal years: figures are restated to the buyer's year, and years not covered are n/a rather than extrapolated. (Task 2)
4. Debt larger than the price, or cash flow too thin for interest: no return is shown when equity is not positive; a funding gap and a broken covenant are named. (Task 4)
5. Adding or removing a peer after editing assumptions in several cases: every edit survives. (Task 7)

---

### Task 1: Statistics that skip missing figures; a safe checker

**Files:** Modify `crates/engine/src/{expr,tape}.rs`, `crates/models/src/export.rs`, `crates/tui/src/words.rs`, `checks/verify.py`. Test `crates/engine/tests/engine.rs`.

**Produces:** `if_err(a, b) -> Expr`; `quantile(q: f64, items: impl IntoIterator<Item = CellId>) -> Expr` (PERCENTILE.INC over the finite items; NaN if none). Excel: `IFERROR(a,b)`, `_xlfn.AGGREGATE(16,6,Dfirst:Dlast,q)`, which needs the items in consecutive rows.

- [ ] Test: quantile of `[4, NaN, 1, 3, 2]` at 0.25/0.5/1 is 1.75/2.5/4; all-NaN is NaN; `if_err(NaN, 7)` is 7; gradient matches bumps; an edit to one item updates the result.
- [ ] Run `cargo test -p tieout-engine`; expect a compile error for the missing functions. Implement. Expect PASS.
- [ ] Replace `eval` in `verify.py` with a parser that accepts only numbers, `D<n>`, `D<n>:D<n>`, `+ - * / ^ >`, brackets and IF, MIN, MAX, EXP, NA, IFERROR, AGGREGATE. Expect `32 of 32 workbooks agree`, and a workbook holding `=__import__("os")` rejected with an error.

### Task 2: `Party`

**Files:** Create `crates/models/src/party.rs`. Modify `crates/data/src/market.rs`, `lib.rs`. Test `crates/models/tests/deals.rs`.

**Produces:**
```rust
pub struct Figures { pub revenue: Option<f64>, pub ebitda: Option<f64>, pub ebit: Option<f64>, pub net_income: Option<f64> }
pub struct Year { pub label: String, pub end: NaiveDate, pub actual: bool, pub f: Figures }
pub struct Party { ticker, name, price, price_date, basic, unvested, options, strike, claims, cash, debt, book_equity, goodwill, assets, balance_date, filing, ltm: Figures, years: Vec<Year>, saved: bool }
impl Party { pub fn from_model(m: &CompanyModel) -> Party }
Options { years, peers: Vec<Party>, target: Option<Party> }
Quote { .., range: Option<(f64, f64)> }  // lowest and highest close in the last year, split-adjusted only
```
`Work::party_year(&Party, field, end: NaiveDate) -> Expr`: the figure for the twelve months ending `end`, as a day-weighted mix of two fiscal years; an exact year within ten days is used as it is; outside the range is NaN.

- [ ] Tests: KO's party reproduces KO's own market capitalisation, enterprise value and LTM figures; it survives a JSON round trip; for a June filer restated to December, revenue is `181/365` of one year plus `184/365` of the next; an uncovered date is NaN.

### Task 3: Trading comparables

**Files:** Create `crates/models/src/comps.rs`. Modify `layout.rs` (`SheetId::Peers`). Test `deals.rs`.

**Produces:** cells `Peer{Cap,Ev,Growth,Margin,EvRevenue,EvEbitda,EvEbit,Pe}.TICKER` and the forward four with suffix `Ahead`; `Stat{High,Upper,Median,Mean,Lower,Low}.METRIC`; `Comps{Low,Mid,High}.METRIC` per share; `Fit{Slope,Intercept,R2,Multiple,Value}`. Sheet: one column per metric; rows for peers, the company itself, statistics and implied value.

- [ ] Tests, with three hand-made parties (EV/EBITDA 8, 10 and 15; one with negative earnings): quartiles, implied value per share worked by hand, the negative P/E skipped, regression equal to a least-squares fit computed in the test; fewer than three usable peers gives no fit; no peers gives no `Peers` rows and nothing breaks.

### Task 4: Buyout

**Files:** Create `crates/models/src/lbo.rs`. Modify `layout.rs` (`SheetId::Buyout`). Test `deals.rs`.

**Produces:** inputs `OfferPremium` 30%, `TermTurns` 3.5, `NoteTurns` 1.5, `PikTurns` 0.5, `RevolverTurns` 1.0, `RevolverFee` 0.5%, `TermSpread`, `NoteSpread`, `PikSpread` (B+, B−, CCC of the rating table), `RateFloor` 0.5%, `Amortize` 1%, `Sweep` 100%, `DebtFee` 2%, `AdviceFee` 1%, `TargetIrr` 20%, `LeverageCovenant` (opening × 1.35), `CoverageCovenant` 1.5, `Sofr.YEAR`; results `SponsorEquity`, `SponsorIrr`, `SponsorMultiple`, `Irr.YEAR`, `Moic.YEAR`, `MaxPrice{,Low,High}` (target, +5 points, −5 points), `From{Growth,Multiple,Debt,Fees,Minority}`, `BuyoutCheck.YEAR`, `SourcesTotal`, `UsesTotal`.

- [ ] Tests on every industrial fixture: sources equal uses; assets equal claims every year; cash rolls; no tranche is negative; the sweep never takes cash below the minimum; the attribution sums to the gain; buying at `MaxPrice` gives exactly the target return (checked by editing the premium); raising the premium lowers the return; zero debt gives the return of the bare cash flows; interest above the limit is carried forward and used later. The first five hold after 60 random edits.
- [ ] Tests: 20 turns of debt gives no return and `trouble` names it; a collapse in margin draws the revolver and reports the covenant's year.

### Task 5: Merger

**Files:** Create `crates/models/src/merger.rs`. Modify `layout.rs` (`SheetId::Merger`). Test `deals.rs`.

**Produces:** inputs `DealPremium` 30%, `StockShare` 50%, `CashUsed` 0, `Synergies` 0, `Phase.YEAR` 1/3, 2/3, 1, `IntegrationCost` 100% of run-rate synergies in the first year, `WriteUp` 25% of the excess price, `WriteUpLife` 15, `BorrowSpread` 0, `DealFee` 1%, `TargetShift` 0; results `NewShares`, `ExchangeRatio`, `HoldersShare`, `Accretion.YEAR`, `CashAccretion.YEAR`, `BreakEven.YEAR`, `Contribution{Revenue,Ebitda,NetIncome,Cap}`, `Pf{Cash,Goodwill,WriteUps,Other,Debt,DeferredTax,Liabilities,Equity,Check}`, `DealLeverage`, `DealReturn.YEAR`.

- [ ] Tests: an all-stock deal at the market price, with no premium, fee, write-up or synergy, has combined net income equal to the sum of the two and holders' shares equal to their shares of market value; the combined balance sheet balances after random edits; `BreakEven` typed in as synergies gives zero accretion; paying a lower P/E than the buyer's own in stock is accretive and a higher one is dilutive.

### Task 6: Finding and loading other companies

**Files:** Create `crates/tieout/src/index.rs`, `crates/tieout/snapshots/{companies.tsv,parties.json}`, `crates/tieout/examples/save_parties.rs` if needed. Modify `load.rs`, `snapshots/market.json`, `crates/tui/src/app.rs` (`Source`).

**Produces:** `Source::suggest(&self, ticker: &str) -> Vec<String>`; `Source::party(&self, ticker: &str) -> Result<Party, Failure>`; `Opened { .., market: MarketInputs }`. `companies.tsv` (ticker, SEC number, SIC, revenue in millions, name) covers US filers above $1bn of revenue, so their tickers open without a contact.

- [ ] Tests: KO's suggestions include PEP, KDP and MNST and not KO; JPM gets none; every saved company has at least three saved parties offline; an unknown ticker names itself in the error.

### Task 7: Screens and commands

**Files:** Modify `crates/tui/src/{app,desk,view,words}.rs`, `crates/tieout/src/main.rs`; test `crates/tui/tests/app.rs`, `crates/tieout/tests/cli.rs`.

**Produces:** screens `5 Peers`, `6 LBO`, `7 Merger`, `8 Range`; keys `a` add a peer or choose the target, `d` drop the peer under the cursor; `Desk::rebuild(&mut self, peers, target)`; `CompanyModel::ranges(&State) -> Vec<Range{label, low, mid, high, note, cell}>`; commands `tieout comps|lbo|merger|range`, each with `--json`.

- Peers load on the first visit to Peers, Merger or Range, off the main thread, and appear one by one. The default target is the largest peer smaller than the company.
- Peers: table, then implied value and a growth-against-multiple scatter. LBO: loud return, terms on the left, debt schedule on the right. Merger: loud first full-year accretion. Range: one bar per method, a line at today's price.
- [ ] Tests: each screen renders at 100×30 and 140×40 without `#`; adding and dropping a peer keeps edits in three cases; a failed peer is named and the others appear; `6` then an edit to the premium moves the return; the range contains the DCF value.

### Task 8: Proof

- [ ] `verify.py`: rebuild comps, buyout (bisecting on cash instead of iterating) and merger by hand from the inputs. `export_all` gives each company three peers and a target, base and stress. Expect every workbook within 1e-9.
- [ ] Full suite, speed run, photographs at both sizes, README and spec updated, one independent review, one fix pass.
