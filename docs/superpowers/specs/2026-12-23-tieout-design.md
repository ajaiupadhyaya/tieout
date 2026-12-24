# Tieout: design

*Working title. "Tie out" is the banker's term for proving that a number agrees with its source.*
Status: **awaiting approval.** Items marked **(call)** are my decisions, not yours; change any of them.

## 1. Intent

A portfolio project that shows strong, thorough financial modeling ability, from fundamentals to advanced work. It is a fast native terminal app: type a US ticker, get a fully linked model built from that company's own SEC filings, change any assumption, and watch everything downstream update.

**Audience.** First: people who hire for investment banking, private equity and equity research. A quant desk is added later in the project's life and gets its own design.

**How it differs from your existing work.** OhCamel covers risk, volatility, options and portfolios. This covers companies: statements, valuation and transactions.

**Success looks like:** a skeptical associate opens it, picks a company they know, checks a number against the 10-K, traces the share value down to that number, breaks an assumption on purpose, and finds the model still balances.

## 2. Goals, non-goals, anti-goals

**Goals**
- Models that are comprehensive, dynamic and demonstrably correct.
- Real data only. Every historical figure traces to a filing, tag and date.
- Edits feel instant; heavy analysis uses the whole machine.
- An interface that is easy to follow, fluid, distinctive and professional.
- A core that a quant desk can use without a rewrite.

**Non-goals for this phase**
- Quant desk features, trading, portfolio tools, or buy/sell recommendations.
- Non-US companies and filers without XBRL data.
- Valuing insurers and REITs. The app shows their reported lines and says valuation is unsupported; it does not produce a bad number.
- Parsing each filing's own XBRL. This phase uses SEC company facts only, which leaves out company-specific tags and most detail by segment or debt tranche. Users can enter that detail with a source note. **(call)**
- A database of precedent transactions or analyst consensus. No free, reliable source exists. Users can enter their own, with a source note.

**Anti-goals: failures even if the code works**
- A number nobody can trace.
- A gap silently filled with zero or an estimate.
- Implied certainty. A forecast is an assumption, and the app always shows which one.
- A generic dashboard look, or speed claims that were never measured.

## 3. Constraints and evidence

Tested on 2026-12-23 on this Mac (M2 Pro, 12 cores, 16 GB; Rust 1.93 installed but not on PATH).

| Source | Use | Result |
|---|---|---|
| SEC `data.sec.gov` company facts | Financial statements | Works; 12–19 years of balance sheets per company |
| SEC `data.sec.gov` submissions | Industry code, filing list, fiscal year end | Works |
| SEC `www.sec.gov` ticker list | Ticker lookup | 403 to a client with no contact details |
| US Treasury daily curve | Risk-free rate, forward curve | Works |
| New York Fed | SOFR | Works |
| Yahoo chart endpoint | Prices, regression beta | Works; unofficial, may break |
| Damodaran (NYU) | Equity risk premium, industry betas and multiples, spreads by rating | Works |
| Ken French library | Factor-based cost of equity cross-check | Works |
| FRED | none | Failed or timed out; not used |
| Cboe option chains | none | Blocked; matters only for the quant desk |

**Filing test, 18 companies, latest fiscal year**
- **Balance sheet**, summed from liabilities, temporary equity and equity: ties exactly for all 14 companies that tag total liabilities. Delta, HCA, Coca-Cola and Walmart do not tag it, so liabilities must be summed from their parts; not yet tested.
- **Cash flow:** ties in 13 with one fixed tag per line. With alternate tags, 17 tie exactly and Pfizer is off by $1M of rounding.
- **Operating income:** no tag at ExxonMobil, HCA, Nucor, Pfizer, JPMorgan or Realty Income. Pre-tax income plus interest is **not** a safe substitute: for Alphabet it gives $159.6B against $129.0B reported. Revenue less total costs matches the reported figure at Caterpillar, Delta, Ford, Alphabet and Union Pacific, but at ExxonMobil and HCA it equals pre-tax income, because their total costs include interest.
- JPMorgan (bank) and Realty Income (REIT) do not fit an industrial template.

**Consequence:** turning tags into clean statements is the hardest part of the data layer and comes first.

## 4. Approaches considered

| | Approach | For | Against |
|---|---|---|---|
| A | Each model as ordinary Rust functions | Simplest, very fast | Tracing, live updates and Excel export must be rebuilt by hand for every model |
| B | A formula language in text files, interpreted | Users can add models without recompiling | Months go into a language, not finance; harder to check |
| **C** | **Models written in Rust as a graph of formulas, compiled to a flat instruction list** | Trace, live updates, exact sensitivities, batch simulation and Excel export all come from one definition | More engine work up front |

**Chosen: C.** You asked for the strongest and most efficient build and left the method to me. One definition of each formula drives the screen, the simulation and the export, so they cannot disagree.

## 5. Architecture

Rust workspace, one binary, five crates with one-way dependencies:

```
tieout-data ──► tieout-models ──► tieout-tui ──► tieout (binary, CLI + app)
                     ▲
              tieout-engine
```

- **engine:** formula graph, evaluation, solvers, sensitivities, simulation. Knows nothing about finance or the screen.
- **data:** fetch, cache, normalise, provenance. One interface per provider, so a paid or keyed source can replace Yahoo.
- **models:** the finance. No network, no drawing.
- **tui:** draws state and sends edits. No finance logic.

### Engine
- Each cell has an id, unit (money, percent, multiple, shares, days), period, formula, and either an assumption or a source.
- The graph compiles to an ordered instruction list. An edit recomputes only the affected cells.
- Subtotals of filed statements are graph formulas too, so trace works from milestone 1.
- Circular references (interest ↔ cash ↔ debt) must be declared, and are solved to a stated tolerance. An undeclared loop is a build error; a loop that does not converge shows as an error, never as its last iterate.
- Reverse-mode differentiation gives the local slope of an output to every assumption in one pass, including through solved loops. It ranks what matters. The ±1pt bars and grids are full recalculations, because real responses are not symmetric. Values at kinks (cash sweep, floors) are flagged as one-sided.
- Simulation evaluates many scenarios per instruction across all cores, with seeded, reproducible random numbers.
- 64-bit floats throughout; filed values are kept as exact decimals for tie-out.

### Data
- Raw responses are cached on disk with source, fetch time and as-of date. The app works offline from the cache.
- Normalisation maps tags to a standard statement by ordered rules: preferred tag, alternates, then derivation from other lines. Every cell records which rule fired. Operating income: the reported tag; else revenue less total costs, with interest removed when those costs include it; else built from its component lines; else marked "not available" for the user to resolve. Never pre-tax income plus interest alone.
- **Tied and mapped are separate claims.** *Tied* means independent reported figures agree within filing rounding: assets against summed liabilities and equity; operating, investing, financing and currency flows against the change in cash; ending cash and net income against the other statements. *Mapped* is the share of each subtotal explained by named lines. The rest appears as a computed "other" line with its size, and is flagged above 5% of the subtotal. "Other" can never make a statement count as tied.
- Industry code decides the template. REITs and insurers show reported lines only, with no industrial template and no valuation. So did banks until milestone 4, which gave them their own.
- Restated figures: latest filing by default; a point-in-time mode uses only what had been filed by a given date.
- SEC asks automated clients to identify themselves. On first run the app asks for a contact string, stores it locally, and sends it only to SEC. Without it, lookup by SEC company number still works.
- The repo ships dated SEC, Treasury and New York Fed snapshots for six companies, and from milestone 4 a bank, enough to reach a full valuation offline. Price, beta, equity premium and spread are stored for those six as single, dated, cited assumptions. Yahoo and Damodaran datasets are fetched by each user, not redistributed. **(call)** Their 36 proposed peers ship in brief as well, each with one dated price and a few totals, so that deals work offline.

## 6. Models

**Foundations**
1. **Historical statements.** Up to 10 years annual, plus quarterly and last twelve months.
2. **Analysis.** Return on invested capital, DuPont, working-capital days, cash conversion, leverage, earnings-quality flags.
3. **Three-statement forecast.** Default five years, extendable to ten. Revenue and margin drivers, working capital by days, PP&E and intangibles rollforward, tax with loss carryforwards, stock compensation, buybacks and dividends, debt schedule with revolver and minimum cash. Base, upside and downside cases.

   **Starting point.** The last 10-K anchors the model, and later 10-Qs are rolled in. The first forecast year is the first year without a 10-K; its remaining months are the full-year forecast less what has been reported.

   **Default drivers (call), always labelled as defaults.** Growth starts at the three-year average and fades in a straight line to terminal growth: 2.5%, never above the risk-free rate. Margins, working-capital days and tax rate hold at three-year averages. Capex converges to what terminal growth and return on capital require. Five years, or ten when starting growth exceeds 10%. Upside and downside move growth and margin by one standard deviation of the company's own history.

**Valuation**

4. **Cost of capital.** CAPM with regression beta and industry beta (unlevered, relevered), implied equity premium, cost of debt from rating spread, factor-model cross-check.
5. **DCF.** Free cash flow to the firm, mid-year convention, stub period, terminal value by growth (with reinvestment tied to return on capital) and by exit multiple, each showing what it implies about the other. The headline is the base case on the growth method. **(call)** Cash flows after the latest balance sheet are discounted to that date, net debt is taken at that date, and equity value is rolled forward to the price date. Full bridge to equity: debt, finance leases, preferred, minorities, and dilution by the treasury stock method. Stock compensation is treated as a real cost. Operating lease cost stays in operating income, so operating lease liabilities stay out of net debt, capital weights and multiples; counting both would double count. **(call)**
6. **Reverse DCF.** The growth or margin the current price requires.
7. **Trading comparables.** Peers suggested by industry code, edited by the user, calendarised, with summary statistics and a regression against growth.
8. **Banks.** Excess-return and dividend discount models in place of an industrial DCF.

**Transactions and credit**

9. **LBO.** Sources and uses, revolver, term loans, notes, PIK, fees and discount, cash sweep, interest-deduction limit, covenants, IRR and multiple, returns attribution, maximum price for a target return.
10. **Merger.** Cash, stock and debt mix, purchase price allocation, deferred tax, synergies, accretion/dilution, break-even synergies, contribution analysis.
11. **Credit.** Coverage and leverage, synthetic rating, Altman Z, debt capacity, downside case, recovery waterfall.

**Advanced**

12. **Simulation.** Correlated driver distributions fitted to the company's history, run through the whole linked model, giving a distribution of value.
13. **Real options.** Option to expand, delay or abandon on a lattice, using cash flows from the model.
14. **Hindcast.** Build the default forecast as of each past filing date with only what was then public, and compare it with what happened. It measures how wrong default forecasts tend to be. It is not a trading signal.
15. **Football field.** All valuation ranges on one chart.

Forward SOFR (derived from the Treasury curve because no free forward curve was found) and LBO spreads (from rating tables, not live deals) are approximations and are labelled so on screen.

## 7. Interface

Runs in any truecolor terminal, including Apple's Terminal, at 100×30 or larger; 140×40 is the design size. Falls back to 256 colors.

```
 KO  Coca-Cola                      10-K FY25 + 10-Q Q3 FY26 · tied ✓ 97% mapped   12/23/26
─────────────────────────────────────────────────────────────────────────────────────
                                      │ VALUE BUILD
   █ █ █ █   █ █ █ █                  │ PV of forecast cash flows          ··· 
   value per share                    │ PV of terminal value               ··· 
   vs price  ···                      │ less net debt, minorities          ··· 
                                      │ diluted shares                     ··· 
 ASSUMPTIONS            FY26E  FY27E  │ WHAT MOVES IT      −1pt      +1pt
 › Revenue growth        ···    ···   │ Discount rate    ▇▇▇▇▇▇│▇▇▇▇▇▇▇▇
   Operating margin      ···    ···   │ Terminal growth     ▇▇▇│▇▇▇▇
   Capex / revenue       ···    ···   │ Margin                ▇│▇
─────────────────────────────────────────────────────────────────────────────────────
 1 Filings 2 Forecast 3 Capital 4 Value 5 Peers 6 LBO 7 Merger 8 Range    ←→ nudge  ⏎ trace  / go
```

- **One loud thing.** Each screen has a single headline answer in large block digits. Everything around it is a quiet, strict grid.
- **Nudge.** Move to any assumption and press ←/→. Every number that changes glows amber briefly and settles, so you can see the effect travel through the model.
- **Trace.** Enter on any number opens its formula and inputs. Keep pressing Enter to walk down to the filed figure, its tag, filing and date.
- **Command bar.** `/` then a ticker, screen or line item. `?` lists the keys for the current screen. Mouse works; nothing requires it.
- **Undo, named cases, and side-by-side comparison** of two cases.
- **Color** **(call)**, from your taste library: ink `#111010`, bone text, one accent, lamp amber. Teal marks editable inputs, matching the banker's blue-input rule. Red means only "does not tie" or "error". Color is never the only signal.
- **Motion** lasts under 200 ms, never blocks a key, and can be turned off.
- Commands also run without the app (for example `tieout dcf KO --json`) for scripting and tests.

**Excel export (call).** Writes a workbook with live formulas, not pasted values, because this audience will want one. It also doubles as an independent check on the engine.

## 8. Proving it is right

- **Filings:** the 18 tested companies form a permanent test set. The three tie tests must pass, or the statement is marked with the reason.
- **Identities on every model:** balance sheet balances each period; cash rolls forward; sources equal uses. An all-stock merger at market price with no fees or synergies must give pro forma net income equal to the sum of the two companies, before purchase accounting effects.
- **Independent routes to one answer:** in a dedicated test set-up with constant leverage by value and discount rates consistent for each method, free cash flow to firm, adjusted present value, equity cash flow and residual income must give the same value.
- **Outside references:** each model has at least one published worked example or a separately written Python calculation, with the source cited.
- **Excel round trip:** a plain exporter arrives in milestone 2 as a test tool; exported workbooks recalculated by a separate spreadsheet program must match the engine.
- **Sensitivities** are checked against small bumps, and random edits must never break an identity.

The claim this supports is that the arithmetic and the historical data are right. It does not make a forecast right; the hindcast shows how wrong forecasts tend to be.

**Speed targets, to be measured and published with the machine and method:** edit to updated numbers under 1 ms; frame under 16 ms; start from cache under 200 ms; 100,000 full-model simulation trials under 1 second.

## 9. Room for the quant desk

The engine has no company-specific ideas in it; the curve, market-data interface, random numbers and simulation are shared; and screens belong to a desk, with this phase shipping the first. No placeholder menus or empty crates are added now. An options data source must be found before that desk is designed.

## 10. Delivery order

Each milestone is usable by itself.

1. **Filings:** data layer, normaliser, historical statements, formula graph, trace down to the filing, app shell.
2. **Value:** live edits and solvers, three-statement forecast, cost of capital (with synthetic rating), DCF, reverse DCF, sensitivities.
3. **Deals:** comparables, LBO, merger, football field.
4. **Depth:** credit, banks, simulation, real options, hindcast.
5. **Showcase:** formatted Excel export, benchmarks, README, demo recording.

The first implementation plan covers milestones 1 and 2. Later milestones get plans once those are working.

## 11. Left to the builder

Crate choices, file layout, exact tag rules, cache format, chart drawing, solver details, key bindings beyond those above, the six snapshot companies (varied industries; a bank is added in milestone 4), and the choice of published examples.

## Changes made after the independent review

- The terminal year is taxed at the full marginal rate, not the three-year average. A 5% rate held for ever overstated Pfizer.
- Depreciation beyond its past share of revenue is charged against operating income. Before, it was added back without being charged.
- Free cash flow keeps its own count of operating losses, so that interest does not shelter operating income twice.
- Affiliates are left out of the bridge where operating income already contains their profit (Exxon Mobil).
- Lines missing from a quarterly report are carried from the annual one, with a note.
- Not delivered in this stage: quarterly and last-twelve-month columns, and choosing a past date in the app.
