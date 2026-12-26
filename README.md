# Tieout

Company valuation, deals, credit and risk in the terminal, where every figure traces back to an SEC filing.

![Tieout running: Coca-Cola valued, an assumption changed, a figure traced to its filing, then each screen in turn](docs/images/demo.gif)

Open a company and Tieout reads its filings, checks that the statements agree with themselves, builds a linked
forecast, works out a cost of capital from today's market, and values the shares. Change any assumption and
everything follows at once. Press Enter on any figure to see its formula, then its inputs, then the filing.

- **Real figures only.** Every reported figure comes from a company's own SEC filings and every market figure from a named
  source, and says which. Every assumption says how its default was set.
- **One linked model.** Forecast, valuation, peers, buyout, merger, credit and simulation run on one set of cells: 2,348
  for Coca-Cola, 3,020 with six peers and a company to buy.
- **Checked twice.** Separate Python code recalculates 74 exported workbooks and agrees to one part in a billion.
- **Fast.** A new value 32 µs after an edit; 100,000 futures of the forecast and its value in 13 ms. [How that was measured](docs/benchmarks.md).
- **Honest about its forecasts.** The app replays them against what happened, and shows how far off they were.

No need to build it to judge it: [`docs/example/KO.xlsx`](docs/example/KO.xlsx) is the Coca-Cola workbook it exports, for the valuation, and
[`docs/example/DAL.xlsx`](docs/example/DAL.xlsx) is Delta's, for the buyout and a merger with United.

## Run it

Needs Rust 1.89 or later. Built and tested on macOS.

```bash
cargo run --release -p tieout -- KO
```

Seven companies work with no network (`--offline`): KO, AAPL, MSFT, HD, NUE and DAL with their peers, and JPM, a bank. About 1,500 of
the largest US companies open by ticker. For any other US filer, use its SEC company number, or let the app look up the
ticker. SEC asks
programs that do this to say who is calling, so the app asks for a name and email once. They are kept in a file only
you can read and are sent only to sec.gov. `tieout contact --forget` deletes them.

| Key | |
|---|---|
| `←` `→` | nudge an assumption (`-` `+` in the year tables, where arrows move) |
| `e` | type one |
| `Enter` | trace a figure to its filing |
| `c` `n` `v` | next case, new case, compare cases |
| `g` | on the value, buyout and merger screens: the result across two assumptions at once |
| `u` `U` | undo, redo |
| `x` | export to Excel, every formula live |
| `a` `d` | add a peer or choose a company to buy; drop a peer |
| `/` | go to any company, screen, line or case |
| `[` `]` | step through the screens; `1`–`9`, `0`, `O` and `H` open one |
| `?` | all keys |

The same models without the app: `tieout statements KO`, `tieout dcf KO --json`, `tieout comps KO PEP KDP`,
`tieout lbo DAL`, `tieout merger DAL UAL`, `tieout range KO`, `tieout credit DAL`, `tieout simulate KO 1000000`,
`tieout options KO`, `tieout hindcast KO` and `tieout export KO`. Add `--learned` to any of them, or to the app, for growth and margins
learned from other companies. For a workbook that came back: `tieout check FILE.xlsx`, `tieout refresh FILE.xlsx` and `tieout FILE.xlsx`.
[What they do](#edits-that-come-back).

## What is modelled

- **Splits.** Share counts, earnings per share and options filed before a stock split are restated to today's shares.
- **Filings.** Up to ten years and the year to date, mapped from XBRL to one standard layout. Four checks per period:
  balance sheet, cash flow, change in cash, and earnings per share.
- **Forecast.** Linked income statement, balance sheet and cash flow. The year under way is what the company has reported plus a forecast of
  the months left, so no case, simulation or price solve can change a reported dollar. The *Stub* screen shows both beside a year ago. Costs you
  name as unusual, such as a write-down, stay in the reported year and leave the years ahead. Interest depends on average debt and cash, which
  depend on interest; the loop is solved, not cut, and one switch charges interest on opening balances instead. Depreciation follows the assets and is charged against profit.
- **Cost of capital.** Industry beta relevered for the company, implied equity premium, a default spread from interest
  coverage. A regression beta, a five-factor cost of equity and each peer's own beta, freed of its debt and
  put at the company's, are shown as cross-checks. Market value counts unvested awards and in-the-money options.
- **Value.** Free cash flow built step by step from EBITDA, mid-year discounting, a terminal value that pays the full tax rate and charges growth for the reinvestment it needs, an
  exit-multiple cross-check, and a reverse DCF: what today's price would need.
- **Cases.** Upside and downside move growth and margins by one standard deviation of the company's own past ten years, at most ten and
  five points. Stress adds its worst single year on top, fading over three. Each says what it was measured from, and any case can be changed or added.
- **Peers.** Six are proposed by industry and size, and you can change them. Their years are restated to the company's
  own fiscal year. Four multiples, on filed and on forecast figures, with quartiles and a line of multiple against growth.
  Beside them: how each is run, every step from its share price to its enterprise value, and how its last twelve months add up.
- **Leveraged buyout.** Sources and uses, four kinds of debt, a cash sweep, covenants, the limit on interest deductions,
  managers who keep shares and a pool of options for them, debt issued at a discount, interest paid in cash or in kind, a dividend paid with new debt,
  each loan from opening to closing balance,
  the sponsor's return and where it comes from, and the highest price that still gives a wanted return. The return and the money
  multiple across the premium, the size of the loan and the year of sale, each against the exit multiple.
- **Merger.** Cash, stock and debt, with every source and use; the exchange ratio, and who owns what beside who brings what; purchase price allocation with deferred tax; savings; change in earnings per share;
  break-even savings; the change across the premium, the share paid in stock and the savings; exchange ratio and ownership across the offer price; return on the price against the cost of capital; the combined balance sheet.
- **Range.** Every method's value side by side, against today's price and the past year.
- **Credit.** Cover and leverage, a rating implied by interest cover, both Altman scores, how much debt the company could
  carry at a chosen rating, a downturn run year by year, and what each class of lender would recover in a failure.
- **Banks.** Interest, fees, costs, provisions and required capital, then the value of returns above the cost of equity.
  The same value has to come out of the cash a bank can pay its owners, and does.
- **Simulation.** Yearly growth and margins drawn from how much the company's own have varied, and moving together as they
  did, through the linked forecast and its valuation, not the peers or deals. The discount rate and long-run growth are
  drawn separately: the first from how far estimates of beta disagree, the second from a judgement. Months already filed
  are not drawn. The screen shows 20,000 futures and what drives their spread.
- **Learned growth and margins**, with `--learned`. Straight lines fitted to 13,458 annual reports of 1,496 companies, each as filed at the time.
  On reports filed after 2018 it came closer than the usual defaults, by 3.1% on sales and 1.1 points on margin, and closer than a guess of no
  change. On the companies in the test data it did worse than the defaults, so it is a switch and not the default. [What was tried and what it showed](docs/forecaster.md).
- **Real options.** What it is worth to be able to expand, close or delay, on a 500-step lattice fed by the model's own
  value, cash flow and assets.
- **Checks in three groups.** Does the model add up, what do the filings prove, and could it happen: negative sales, margins no year has shown,
  a broken covenant with its first year, a buyout that runs out of money. A filing check that cannot be made is never ticked. Each assumption has its own limits, the same in the app and in Excel.
- **Hindcast.** The default forecast rebuilt as of each past annual report, with only what was public then, against what
  happened. One year ahead, the defaults miss revenue by more than a guess of no change for five of the seven companies
  shipped with the app, and margin for all seven. That is why the app treats them as a starting point. The hindcast measures
  error; it is not a trading signal. [Other rules for margins](docs/margins.md) were tried on 23 companies, and what that decided is written there.

![Tracing a figure to its filing](docs/images/trace.png)
![Buyout screen](docs/images/lbo.png)
![The buyout's return across premium, loan and year of sale](docs/images/tables.png)
![Six peers: how each is run, and from share price to value](docs/images/peers.png)
![Four cases compared](docs/images/cases.png)
![Range screen](docs/images/range.png)
![Simulation screen](docs/images/risk.png)
![Hindcast screen](docs/images/hindcast.png)

## The workbook

`x` in the app, or `tieout export KO`, writes the model as a workbook laid out like the screens. The command adds the peers the
app would propose, and `tieout export DAL dal.xlsx UAL` adds a merger with a third company.

![Coca-Cola's summary in Excel](docs/images/workbook.png)
![Delta's summary in Excel, with a buyout and a merger with United](docs/images/workbook-delta.png)

- The first page is the summary: the case on show and the value in each, every method against today's price, what a buyout and a merger
  are paid with and return, and eight years at a glance. Live checks in three groups and a link to every tab come after it.
- Choose a case by its number at the top of the summary and the whole workbook follows, with its name at the top of
  every tab. The *Cases* tab holds what each assumes, side by side, and compares value, returns, leverage and earnings per share for all of them at once.
- Every line of the model is a formula. Assumptions are blue on yellow; change one and the whole workbook follows.
- Money and shares are held in millions, so typing 150 means $150 million. Per-share figures are in dollars.
- Rows can be copied. A forecast row is one formula across, with `$` where years share an assumption, and a year stands in the same
  column on every tab. A cell that has to differ, such as a first year that is part reported, has a dotted border.
- No circular references. Interest depends on cash and cash on interest, so the *Interest* tab works the figures out in twelve passes,
  one under the other, and a check fails if the last pass still moved anything.
- No macros, no hidden tabs, no nested `IF`s, no formula over 150 characters, and nothing newer than Excel 2010.
- The case on show and the state of all checks show at the top of every tab.
- Sensitivity tables, two on *Value*, six on *LBO* and, when there is a company to buy, six on *Merger*, and the comparison of the
  cases are real Excel data tables, so they follow too. So does the football field.
- An assumption changed before the export, in the app or in an earlier workbook, is marked with what it was.
- Every tab prints on landscape letter pages, with its headings repeated and the file, tab, page and date at the foot. A dollar sign stands on
  first and total rows only. Older years and workings are grouped, so they fold away, and never hidden.
- *Sources* lists every figure: where it is, how it is worked out, and for a filed one the tag, the form and a link to the filing.
- The simulation and the option values cannot be formulas. They are copied from the app, and labelled as copies.

### Edits that come back

Change the workbook in Excel, save it, and Tieout reads it back. It never writes to the file you give it.

| | |
|---|---|
| `tieout check KO.xlsx` | lists every assumption that was changed, with what it was, and everything that is wrong with the file |
| `tieout refresh KO.xlsx NEW.xlsx` | writes a new workbook from today's filings and prices, with your changes in it |
| `tieout KO.xlsx` | opens the app with the workbook's cases, peers and changes |

- *Sources* holds what Tieout itself would use for every typed figure, in every case. What you changed is told from that, so it still works
  after a new filing or price. What you did not touch follows its source.
- A change is kept if it is a number within the limits of its assumption, the same limits as in the app. Anything else is listed with its cell and
  the reason: words, a blank, 120% tax, a filed figure, a formula typed over, a year that has been reported since.
- The check also writes the workbook again from the file's own figures and compares the two: formulas that were rewritten or typed over, rows that no
  longer copy across, error values, checks that fail, and any figure the engine does not agree with. It names where a fault starts and counts what follows from it.
- Rows may be inserted. Notes and formulas you add are counted, but they do not come along to the new workbook.
- `--json` prints all of it. The check ends with status 1 if something is wrong or was not kept.

## How it is checked

- `checks/verify.py` recalculates every formula, sensitivity table and comparison in 74 exported workbooks (16 companies and 7 banks,
  base and stressed, four with interest on opening balances, 16 with other cases on show, changed by hand or added, two with learned growth and margins, five with every new deal term in use, and Ford without its debt figure) with separate Python code, and rebuilds each forecast, valuation, peer comparison, buyout, merger, credit view and bank by
  hand. It prices the options on its own lattice and repeats single trials of the simulation. All agree to one part in a
  billion. A second simulation, drawn with Python's own random numbers, has to agree within sampling error on the mean value
  and on the spread and correlation of what is drawn.
- It also rebuilds every case of every workbook by hand but Ford's without debt, measures again from the filed years how far the
  upside, downside and stress cases go, and then does what a person would: changes the assumptions and the case on show, and expects
  the middle of every table to equal the live figure.
- `checks/structure.py` audits how each workbook is built: circular references, rows that stop copying across without a mark, missing `$`,
  numbers buried in formulas, long formulas, nested `IF`s, hidden rows and tabs, and years out of line. `checks/plant.py` then
  plants 57 faults, one at a time, to prove that the checkers catch each, and tries an untouched copy to prove that they pass it.
- Each of the 74 workbooks is also read back as it is written, and has to give the same cases with nothing to report. Tests change copies and expect every change
  back, every refusal with its reason, and every planted fault at the cell where it starts.
- Excel itself agrees. Coca-Cola, Delta and JPMorgan were opened in Excel for Mac, changed there and saved: Coca-Cola on Stress
  with a higher discount rate and a larger loan; Delta on Downside with slower terminal growth, a lower buyout premium and more stock in the
  merger; JPMorgan on Upside with a higher discount rate. All 6,195, 6,394 and 1,535 figures Excel saved match the Python
  check to one part in a billion. A case number that does not exist was refused. Earlier rounds did the same for the other deal
  terms. This was done by hand, for those three companies.
- Published worked examples are reproduced: Damodaran's two-stage value, his Goldman Sachs valuation of May 2011 and three
  of his real options, and an American put from Hull. So are worked examples of the treasury stock method, the steps from share price to
  enterprise value, last twelve months, free cash flow, unlevering a beta, an exchange ratio, a contribution analysis and the new buyout terms.
- Tests run on real filings from 24 companies. For the first 18, in every year held, no company's net income disagrees
  with its reported earnings per share. In the latest year, cash flow ties for each one. The balance sheet check is independent for 15 of the
  18; Coca-Cola, HCA and Walmart do not report total liabilities, and the app says "not testable" instead of ticking them.
  For the seven banks the latest year ties. JPMorgan's, Wells Fargo's and Goldman's income statements also add up to the
  dollar from filed lines in all ten years; for the other four, some years have a line worked out from the rest.

```bash
cargo test --workspace
cargo run --release -p tieout-models --example export_all -- books
uv run --no-project --with openpyxl python checks/verify.py books
uv run --no-project --with openpyxl python checks/structure.py books
uv run --no-project --with openpyxl python checks/plant.py books
```

All five also run on every pull request. The tests and the export run there with the network off, on the saved filings.

## Speed

Measured on an Apple M2 Pro. The targets were set before anything was built. [All the measurements, and the method](docs/benchmarks.md).

| | Target | Median |
|---|---|---|
| Edit an assumption, new value | under 1 ms | 32 µs |
| Key press to finished frame, value screen | under 16 ms | 5.9 ms |
| Start the program and value a company from saved data | under 200 ms | 37 ms |
| 100,000 futures of the forecast and its value | under 1 s | 13 ms |

## Limits

- Not for insurers or REITs, nor for brokers and fund managers without net interest income. They open with their filings only, and the app says why.
- For banks there are no peers, deals, credit or option screens. Required capital is held at the latest ratio of tangible
  equity to tangible assets, not at the bank's regulatory minimum, which the tagged filings do not give.
  A bank keeps the return it earns above its cost of equity in the last forecast year for ever unless you lower that share.
  For JPMorgan that is 44% of the value.
- The simulation's spreads come from ten years at most and are capped, so rare disasters are under-represented. In the
  hindcast its 5–95% band held fewer results than the 90% it should.
- The upside and downside cases add one standard deviation in every forecast year. Five such years in a row are much rarer than one, so
  read them as wide bounds, not as likely outcomes.
- A credit rating here is read from interest cover alone. A company that would be worth more than it owes even on earnings
  that barely pay its way gets no recovery figure in the headline. Recovery uses a usual multiple and typical liquidation rates, not
  the company's own loan documents.
- Option values rest on the share price's volatility and on round assumptions about size and cost, which you should replace.
- US filers that report in US dollars. Prices come from Yahoo Finance, an unofficial source that can change or stop.
- Default assumptions are mechanical: recent ratios carried forward and growth fading to the long-run rate. They are a
  starting point, and for some companies the result is far from the market price.
- Companies differ in how they tag filings, so some lines are chosen by rule. Each traced figure says whether it was
  reported, derived or a remainder. Anything unidentified is shown as "other", and a tag the rules do not know can be missed.
- A line missing from the latest quarterly report is carried from the annual one, with a note. If total debt or cash is
  missing, the valuation starts from the annual balance sheet. Debt found in neither is `n/a` until you type it, as with Ford.
- Exxon Mobil's operating income can only be read together with its affiliates' profit, so their stakes are not added again.
- Pension deficits are mentioned in the notes but not deducted from value.
- Peers' and targets' forecasts are Tieout's own at default assumptions, not analyst estimates, and the same goes for the
  growth they are compared on. A recent merger distorts them.
- A company that files no debt line, share count or operating profit has `n/a` multiples until you type the figure.
- Loan terms are common shapes and spreads by rating, not quotes. The base rate is read from the Treasury curve, because
  no free SOFR forward curve exists. New merger debt is not repaid in the years shown.
- Tags do not say which costs were unusual, so none is removed for you. Coca-Cola's $3.1 billion for fairlife in 2024 has no standard tag; typing it adds about $4 a share.
- The loan rate for each year is worked out from Treasury par yields, used as if they were zero-coupon rates. That is an approximation.
- There are no separate quarterly columns yet, and no way to choose a past date from the app.
- `tieout check` compares formulas only while the company has the same lines as when the file was written. After a new report it still reads your
  changes, and says that the rest was not compared. Workbooks written before it existed cannot be read back.
- Twelve passes settle interest in every workbook tried. An extreme change made in Excel could need more; a check on the summary says so.

Tieout shows what assumptions imply. It is not investment advice.

## Layout

`engine` compiles formulas to a flat list and recomputes only what changed. `data` fetches, caches and maps filings.
`models` builds the company model and the workbook. `tui` is the interface. `tieout` is the program.
`docs/record.py` makes the pictures on this page by running the program.

Licensed under the [MIT License](LICENSE). The filings and market data belong to their sources.

Data: SEC EDGAR, US Treasury, Yahoo Finance, Aswath Damodaran (NYU Stern), Kenneth French (Dartmouth).
