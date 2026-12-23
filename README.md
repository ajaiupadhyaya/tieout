# Tieout

Company valuation in the terminal, where every figure traces back to an SEC filing.

![Value screen](docs/images/value.png)

Open a company and Tieout reads its filings, checks that the statements agree with themselves, builds a linked
forecast, works out a cost of capital from today's market, and values the shares. Change any assumption and
everything follows at once. Press Enter on any figure to see its formula, then its inputs, then the filing.

## Run it

Needs Rust 1.89 or later. Built and tested on macOS.

```bash
cargo run --release -p tieout -- KO
```

Six companies work with no network (`--offline`): KO, AAPL, MSFT, HD, NUE and DAL. Twelve more open by ticker
straight away. For any other US filer, use its SEC company number, or let the app look up the ticker. SEC asks
programs that do this to say who is calling, so the app asks for a name and email once. They are kept in a file only
you can read and are sent only to sec.gov. `tieout contact --forget` deletes them.

| Key | |
|---|---|
| `←` `→` | nudge an assumption (`-` `+` in the year tables, where arrows move) |
| `e` | type one |
| `Enter` | trace a figure to its filing |
| `c` `n` `v` | next case, new case, compare cases |
| `u` `U` | undo, redo |
| `x` | export to Excel with live formulas |
| `/` | go to any company, screen, line or case |
| `?` | all keys |

The same models without the app: `tieout statements KO`, `tieout dcf KO --json`, `tieout export KO`.

## What is modelled

- **Splits.** Share counts, earnings per share and options filed before a stock split are restated to today's shares.
- **Filings.** Up to ten years and the year to date, mapped from XBRL to one standard layout. Four checks per period:
  balance sheet, cash flow, change in cash, and earnings per share.
- **Forecast.** Linked income statement, balance sheet and cash flow. Interest depends on average debt and cash, which
  depend on interest; the loop is solved, not cut. Depreciation follows the assets and is charged against profit.
- **Cost of capital.** Industry beta relevered for the company, implied equity premium, a default spread from interest
  coverage. A regression beta and a five-factor cost of equity are shown as cross-checks.
- **Value.** Mid-year discounting, a terminal value that pays the full tax rate and charges growth for the reinvestment it needs, an
  exit-multiple cross-check, and a reverse DCF: what today's price would need.

## How it is checked

- `checks/verify.py` recalculates every formula in 32 exported workbooks (16 companies, base and stressed) with separate
  Python code, and rebuilds each forecast and valuation by hand. All agree to one part in a billion.
- The two-stage method reproduces a published worked example by Damodaran.
- Tests run on real filings from 18 companies. In every year held, no company's net income disagrees with its reported
  earnings per share. In the latest year, cash flow ties for each one. The balance sheet check is independent for 15 of the
  18; Coca-Cola, HCA and Walmart do not report total liabilities, and the app says "not testable" instead of ticking them.

```bash
cargo test --workspace
cargo run --release -p tieout-models --example export_all -- books
uv run --no-project --with openpyxl python checks/verify.py books
```

## Speed

Measured on an Apple M2 Pro with `cargo run --release -p tieout-tui --example speed`. Coca-Cola's model has 1,369 cells.

| | Median | 99th percentile |
|---|---|---|
| Edit one assumption, value recomputed | 9 µs | 12 µs |
| Edit growth in every year, value recomputed | 13 µs | 18 µs |
| Key press to finished 140 × 40 frame | 2.5 ms | 2.6 ms |
| `tieout dcf KO` from cache, whole process | 41 ms | |

A frame includes the sensitivity chart, the 25-cell grid and the reverse DCF, all recomputed on each key press.
It excludes the time the terminal itself takes to paint.

## Limits

- Not for banks, insurers or REITs yet. They open with their filings only, and the app says why.
- US filers that report in US dollars. Prices come from Yahoo Finance, an unofficial source that can change or stop.
- Default assumptions are mechanical: recent ratios carried forward and growth fading to the long-run rate. They are a
  starting point, and for some companies the result is far from the market price.
- Companies differ in how they tag filings, so some lines are chosen by rule. Each traced figure says whether it was
  reported, derived or a remainder. Anything unidentified is shown as "other", and a tag the rules do not know can be missed.
- A line missing from the latest quarterly report is carried from the annual one, with a note. If total debt or cash is
  missing, the valuation starts from the annual balance sheet. Debt found in neither is `n/a` until you type it, as with Ford.
- Exxon Mobil's operating income can only be read together with its affiliates' profit, so their stakes are not added again.
- Pension deficits are mentioned in the notes but not deducted from value.
- There are no separate quarterly columns yet, and no way to choose a past date from the app.
- Exported workbooks have been recalculated in Python, not in Excel itself.

Tieout shows what assumptions imply. It is not investment advice.

## Layout

`engine` compiles formulas to a flat list and recomputes only what changed. `data` fetches, caches and maps filings.
`models` builds the company model and the workbook. `tui` is the interface. `tieout` is the program.

Data: SEC EDGAR, US Treasury, Yahoo Finance, Aswath Damodaran (NYU Stern), Kenneth French (Dartmouth).
