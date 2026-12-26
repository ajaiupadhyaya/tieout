# Excel plan: a workbook a banker would trust

**Goal.** Someone in investment banking or private equity opens the file, presses `F2` on any cell, changes a case, prints
a page, and finds nothing they would have done differently.

**Status.** Stages 1 to 3 are built, and after each one KO, DAL and JPM were opened, edited, saved and compared in Excel itself. Stage 5 is built, and KO made the round trip through Excel for Mac. Stage 4 is proposed. The table below describes the workbook before stage 1.

## Where the workbook stands

The arithmetic is right: 47 workbooks agree with separate Python code, and three were recalculated by Excel itself. What
is weak is how it is built. Measured on `docs/example/KO.xlsx` on 23 December 2026:

| Finding | Evidence | Why it matters |
|---|---|---|
| **It can open with an error** | With another workbook already open whose iteration is off, Excel shows "There are one or more circular references" and marks cell E19 | Excel takes this setting from the first workbook opened, and a banker always has one open |
| **Formulas cannot be copied** | 1 of 1,587 formulas has a `$`. `=F24*(F9-Value!B7-Risk!C18)` copied right points at the wrong assumption | Copying across is the first thing anyone does. Both standards ask for consistent formulas |
| **Rows are not one formula** | Of 138 forecast rows, 91 copy across today, 26 need only `$`, about 21 differ | A row that changes midway is the classic hidden error |
| **Numbers are buried in formulas** | Discount periods (`^(-1.7465753424657535)`), capital spending weights (`0.6`, `0.4`), the rating scale | Hard-coded numbers are on every grader's list of faults |
| **Formulas are too long** | 40 exceed 150 characters; the rating formula has 1,478, as nested `IF`s | Nobody can check it |
| **Units are a trap** | Money is held in dollars and shown in millions, so typing 150 enters $150 | Bankers type millions |
| **Years move between tabs** | FY26E is column E on Forecast, B on LBO, P on Workings | One time ruler is a rule in both standards |
| **One case only** | The app has cases; the workbook does not | A live case selector is expected |
| **Deals have no grids** | LBO and Merger have no sensitivity tables | Return grids are standard in LBO tests |
| **The sample is a poor deal** | Coca-Cola as a buyout: 30.2x paid, −5.4% a year. Delta: 9.3x, 14.8% | The sample is what a recruiter opens |

Already good, and to be kept: live formulas throughout, real data tables, blue/black/green colours, input cells with a fill,
frozen headings, checks, a source link for every filed figure, no macros, no external links, no hidden sheets.

## Tested first

The ideas that could have sunk the plan were tried before it was written.

1. **Return grids through the debt schedule work.** A 5 × 5 data table of sponsor return, by premium and term loan, was put
   in the LBO tab and filled by Excel. All 25 values match the Python check to 1e-15.
2. **The loop can go, and interest on average balances can stay.** Excel's repeated calculation can be replaced by a fixed
   number of passes written out as ordinary formulas. In the 38 workbooks measured, base and stressed, 11 passes at most settle every loop to
   one part in a billion.
3. **A switch alone hides a loop; it does not remove it.** With today's breaker on and iteration off, Excel opens the file
   without a warning, but the interest is then zero. FAST rule 3.03-11 warns about loops left on an inactive branch.

## Decisions

- **No circular references at all.** Banks often accept a loop with a breaker. FAST 1.01-11 and the ICAEW code advise against
  one, and the test above shows how it fails. Twelve passes sit on their own tab, with a check that the last changed nothing. A switch
  chooses interest on average or opening balances. The option-dilution loop has an exact algebraic answer.
- **Millions in the cells**, for money and shares. Per-share figures stay in dollars.
- **US banking colours**, as today. Sources disagree on red and purple, so neither is used for a link.
- **No macros, no named ranges in formulas, no functions newer than Excel 2010.** Macros are often blocked, names slow down
  tracing, and new functions fail on older versions. FAST advises against names in most cases; the ICAEW code allows them.
- **The app and the workbook stay one model.** Every feature goes into the engine first and is exported, so the terminal, the
  workbook and the Python check cannot drift apart.
- **Real data only.** Upside and downside cases start from how much the company's own growth and margins have varied, and say so.

## Stage 1: Safe in a banker's hands

The foundation. Little of it is visible, and everything else depends on it.

- [x] Replace loops with written-out passes on an `Interest` tab; solve option dilution algebraically; turn iteration off;
      remove the circuit breaker; add the average/opening switch to the app and the workbook
- [x] Hold money and shares in millions, on every tab including Sources
- [x] Write `$` anchors wherever a row or block shares a cell
- [x] Give each year the same column on every tab that has a timeline
- [x] Move buried numbers to labelled cells: a period row (dates, year fraction, discount period, exit year), spending weights,
      tax and day-count constants
- [x] Put the rating scale in a lookup table; no nested `IF`s; split anything over 150 characters
- [x] Show the master check in the frozen heading of every tab
- [x] Mark a year whose formula must differ (part-reported first year, extra final year)

*Done when:* Excel opens it without a warning while another workbook is open and iteration is off; every forecast row is one formula
across, or marked; no unlabelled constant is left; values equal today's to one part in a billion.

*As built.* The longest formula has 145 characters. Exceptions the audit allows, and why:

- 0 and 1 stay in formulas, and so do three numbers in one place each: half of a sum, more than two points for a line, and 365 days
  in a year. The percentiles of a peer table are named by their row's label.
- A marked cell is only known to differ. What it says is checked by recalculating it and by the rebuild by hand.
- The *Filings* tab has years the forecast tabs do not, so its columns follow the filings. Its "other" lines are remainders, and
  differ between years when the company files different lines; those cells are marked.
- A timeline row may have two marked changes at most outside *Filings*. More than that is reported as a patchwork.
- Figures that are neither filed nor assumptions, such as Altman's weights, are labelled "given" in Sources.

`checks/plant.py` plants 20 faults and controls in how a workbook is built and 9 in its values.

## Stage 2: Cases and returns

- [x] `Cases` tab: Base, Upside, Downside and Stress side by side, a drop-down for the live case, its name on every tab
- [x] A case comparison: value, return, leverage and earnings per share for all cases at once
- [x] LBO grids: return and money multiple by entry premium × exit multiple, by leverage × exit multiple, and by exit year × exit multiple
- [x] Merger grids: change in earnings per share by premium × share paid in stock, and by premium × savings
- [x] A DCF grid by discount rate × exit multiple, beside the one by discount rate × growth

*Done when:* the middle of every grid equals the live case after any change, and all grids match the Python check.

*As built.* The cases and grids are worked out by the engine, shown in the app (`v` and `g`) and exported from there.

- Upside and downside are one standard deviation of the company's own yearly growth and margin over ten years, held at ten and five
  points. For 13 of the 23 companies tested the cap decides one of the two, and the tab says so. Stress is the downside plus the worst single year
  of the ten, fading over three.
- The switch takes a number, not a name, because names can be changed and two cases may share one.
- Only what differs between cases is held on the `Cases` tab; its cell elsewhere becomes a green link. Everything else follows the
  base case, so a table never varies a figure that the case overrides from another tab.
- The comparison is a data table over a trial cell, so all cases are worked out at once and the switch stays where it is.
- By the last year a downturn has faded, so earnings per share and leverage are compared in the year it comes as well.
- Banks have the two value grids and the comparison only: they have no deals.
- A table steps past what a deal allows: more than all of the price in stock, or a loan below nothing. Those cells show an error value,
  in the app and in Excel, instead of a figure that means nothing.
- Years of sale have no middle that is the live case. The live case is the last year, so it is the bottom row that equals it.

## Stage 3: Deal depth

- [x] LBO: management rollover, option pool, original issue discount, cash or in-kind interest by tranche, dividend
      recapitalisation, a roll-forward for each tranche (opening, drawn, repaid, closing)
- [x] Merger: exchange ratio and ownership by offer price, contribution analysis beside ownership, full sources and uses
- [x] Peers: each step from share price to enterprise value, dilution by the treasury stock method, last-twelve-months build
      (year + this year to date − last year to date), operating statistics beside multiples
- [x] DCF: a free cash flow build from EBITDA to unlevered cash flow on one page, and a cost of capital page with each peer's beta if the data supports it

*Done when:* published worked examples are reproduced for each new mechanism, and the Python check rebuilds each by hand.

*As built.*

- Every new deal term starts at nothing, so a buyout gives the same return as before until one is typed. Five more test workbooks use them all.
- Market value now counts awards and in-the-money options, in the cost of capital, the multiples and the value per share. It moves a
  company's figures only where it has filed them.
- The app keeps free cash flow on Forecast and peers' betas on Peers. The workbook moves them to *Value* and *Capital*, so each is on one page.
- A peer's debt, preferred stock, outside owners and cash are separate steps. When a peer files no figure, its multiples stay `n/a` until one is typed.
- The peers shipped with the app were fetched again on 24 December 2026, because the older copies lack the new figures.
- In Excel: KO with a 2% issue discount, half its senior interest in kind, managers with 20% and 10% of options, a dividend loan in
  FY28E, another count and strike of a peer's options, and 75% stock; DAL on the Upside case with a dividend loan and a 45% premium; JPM with one point
  more capital and discount rate. 5,589, 5,470 and 1,277 figures compared, none apart by more than one part in a billion.
- The *Merger* tab has two more tables, by offer price. `checks/plant.py` plants 51 faults and tries two untouched copies.

## After stage 3: the senior review

- [x] Every finding checked against the code, then fixed, tested and left, or refused. [Point by point](../../review/response.md).
- [x] KO, DAL and JPM opened, edited, saved and compared in Excel again: 6,288, 6,118 and 1,505 figures, none apart by more than one part in a billion

## Stage 4: Looks like a deal book

- [x] A one-page summary: football field with a line at today's price, sources and uses, returns, key figures and the live case
- [x] Every tab prints cleanly: print areas, repeated headings, footers with file, tab, page and date
- [x] Number formats by convention: `$` on first and total rows only, `(1,234)`, `–`, `11.2x`; a rule above subtotals
- [x] Workings and history grouped, never hidden; links from the summary to each tab and back
- [x] Two samples: Coca-Cola for valuation, Delta for the buyout and merger; new README pictures

*Done when:* the printed PDF of every page has been looked at, and each sample opens on a page worth a screenshot.

*As built.*

- The case is chosen by number at the top of the Summary, beside the value per share in each case. The Cases tab shows the choice as a link.
- The football field is a chart of points whose error bars are the bars. That way the line at today's price shares their scale: two kinds of chart
  in one frame would each have their own. Its helper figures stand to the right of the printed page.
- `tieout export TICKER FILE TARGET` adds a merger, so Delta's sample could be made without the app.
- Excel ignores page breaks when it is told to fit a tab to a page, so the scale and the breaks are worked out here. Sources alone is fitted to the width.
- Where no price earns the sponsor the return it wants, as on Delta's Downside, the highest price shows as a grey `#N/A`.
- Printed to PDF with LibreOffice: 86 pages for KO, 90 for DAL and 28 for JPM. All pages of KO and JPM were looked at, 58 of them, the lists of
  sources, only as small pictures; for DAL, those that differ from KO's. LibreOffice leaves Excel's data tables blank, and the pages have not been
  printed from Excel itself.
- KO, DAL and JPM opened in Excel for Mac, edited, saved and compared: 6,195, 6,394 and 1,535 figures, none apart by more than one part in a
  billion. Those copies were exported before a few last changes of layout and before stage 5 added its columns to Sources. No figure or formula of the model changed after them.
- A case chosen on the Summary comes back with `tieout check` and `tieout refresh`: tried on DAL's Downside, recalculated by LibreOffice.
- `checks/plant.py` plants 57 faults, four of them new on the Summary, and tries two untouched copies.

## Stage 5: `tieout check FILE.xlsx`

What an ordinary template cannot do: the program reads a workbook back after someone has edited it.

- [x] List the assumptions that changed, with old and new values, and load them into the app
- [x] Find formulas typed over with numbers, rows that no longer copy across, broken checks and new error values
- [x] Recalculate with the engine and report any cell where Excel and Tieout disagree
- [x] Leave the file untouched; print a report, or `--json`
- [x] Added: `tieout refresh FILE.xlsx` keeps the changes in a new workbook from today's data

*Done when:* planted faults of each kind are found and clean files raise none.

*As built.*

- The file says what Tieout itself would use for each typed figure, in new columns of *Sources*. So a change can be told from a new filing or price without the
  data the file was made from. Nothing is hidden, and it survives other programs.
- The app opens with all the cases of the workbook and not with one more, because a person may have changed several.
- Limits are those of the app. What cannot be used is listed with its cell and the reason, and never guessed at: “5%” typed as words is not read as 5%.
- To find what is wrong, the workbook is written again from the file's own figures and compared cell by cell. Rows are found again by their labels and links, so inserting
  some is no fault. Only where a fault starts is listed; what follows from it is counted.
- It does not depend on stage 4. Nothing is found by its place on the *Summary*.
- The new dependency is `calamine`, which the tests already used.
- In LibreOffice: KO with rows inserted on four tabs, a tax rate, a loan and Upside's growth changed, recalculated and saved. All three came back and every figure agreed
  with the engine. LibreOffice does not fill Excel's data tables, and the check said so.
- In Excel for Mac: Upside's growth and the term loan changed, a row inserted on LBO, and saved. Both changes came back, and every figure agreed with the engine, Excel's data
  tables included. Then 100 was typed over the price per share on LBO: the check named that cell, its formula, and 103 figures that follow from it.

## The checker grows with it

`checks/verify.py` gains a structure audit that fails the build of any workbook with a circular reference, a missing anchor, an
unmarked change along a row, an unlabelled constant, a formula over 150 characters, a nested `IF`, a hidden row or tab, or a
timeline out of line. Faults are planted for each rule, to prove it is seen. Every stage ends with KO, DAL and JPM
opened, edited, saved and compared in Excel itself.

## Order, and what could go wrong

Each stage is a separate branch and pull request. The first comes first: deal features built on unanchored formulas would be rebuilt later.
If time is short, stages 1 and 2 bring most of the credibility.

- Changing units touches every formula that mixes money with plain numbers. The engine knows each cell's unit, so a unit test can find them.
- Twelve passes add formulas. If they are unwieldy, the interest lines can be combined algebraically first.
- Convergence was measured on 38 workbooks, not proved. The check on the last pass catches a company that needs more.
- Reading edited files needs a new dependency, to be chosen in stage 5.
- `rust_xlsxwriter` does not write data tables. We already add them ourselves, and will go on doing so.

## Left out

- **Precedent transactions.** Deal multiples are not in tagged filings, and a table of remembered deals would break the rule on real
  data. Possible later from merger proxy statements.
- **Convertible preferred, earn-outs and add-on purchases.** They appear in four-hour tests, but belong to particular deals.
- **An Excel add-in.** A separate product.

## Sources

Standards: [FAST Standard 02c](https://www.fast-standard.org/) (rules 1.01-02, 1.01-03, 1.01-11, 2.01-08, 2.03-05, 3.02-01, 3.03-01, 3.03-07,
3.03-11, 3.04-01; on names, the note to 1.03-02) and the [ICAEW Financial Modelling Code](https://www.icaew.com/-/media/corporate/files/technical/technology/excel-community/financial-modelling-code.ashx).

Banking practice: Wall Street Prep on [conventions](https://www.wallstreetprep.com/knowledge/financial-modeling-best-practices-and-conventions/),
its [basic](https://www.wallstreetprep.com/knowledge/lbo-modeling-test-example-solutions/) and
[advanced](https://wallstreetprep.com/knowledge/advanced-lbo-modeling-test-4-hour-example) LBO tests and
[comparable companies](https://www.wallstreetprep.com/knowledge/comparable-company-analysis-comps/);
Financial Edge on the [90-minute LBO test](https://www.fe.training/free-resources/careers-in-finance/90-minute-lbo-modeling-test/) and
[merger models](https://www.fe.training/free-resources/financial-modeling/how-to-build-a-merger-model/);
[what interviewers look for](https://ibinterviewquestions.com/blog/what-interviewers-look-for-excel-modeling-tests);
[formatting in banks](https://ibinterviewquestions.com/guides/valuation-investment-banking/formatting-standards-color-conventions-ib-models);
Macabacus on [model audits](https://macabacus.com/lp/excel-model-auditing).

Excel: [iteration follows the first workbook opened](https://learn.microsoft.com/en-us/answers/questions/5183980/enable-iterative-calculation-issue);
the [library's own documentation](https://docs.rs/rust_xlsxwriter/latest/rust_xlsxwriter/).

Not established: no public source shows a bank's internal template, and the training sites disagree on some points. Wall Street Prep's
pages on circular interest and accretion could not be read.
