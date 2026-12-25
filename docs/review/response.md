# Answer to the senior modeling review

The review of 24 December 2026 looked at revision db881e1. This says what each finding led to. Coca-Cola figures use the same saved
data as the review: shares at $93.59 on 23 December 2026. Money is in US$ millions unless it says otherwise.

## What moved

| | Reviewed | Now |
|---|---:|---:|
| Value per share, Base | $45.55 | $46.15 |
| Upside | $80.01 | $76.42 |
| Downside | $23.98 | $25.97 |
| Stress | $23.26 | $25.15 |
| Fourth-quarter sales, Upside | 17,635 | 14,023 |
| Fourth-quarter sales, Downside | 8,047 | 11,659 |
| Fourth-quarter margin if margins alone had to explain the price | 121.9% | 49.5%, and flagged |
| Change in this year's sales from ten points more growth | 4,794.1 | 1,182.2 |
| Value with fairlife left out of future costs | $49.87 | $50.47 |
| Value per share, exit multiple | $76.56 | $77.10 |

## Findings taken

| Finding | What was done |
|---|---|
| **1. The remaining quarter** | The first year is what was reported plus a forecast of the months left. Cases, simulations and price solves move only those months. A new *Stub* screen and tab show the two beside a year ago, with the borrowing and cash that lead to year-end. |
| **2. Checks that answer the wrong question** | Three groups: does it add up, what do the filings prove, could it happen. A broken covenant shows its first year and its worst. A check that cannot be made says so. The same groups are in the app, the workbook and `--json`. |
| 2. Limits on inputs | One table of limits for the app, Excel's validation and the checks. A 120% tax rate is refused when typed and flagged when pasted. |
| 2. The multiple method failed with the growth method | They are separate. At 7.5% long-run growth the first is `n/a`, the second still $76.85. |
| 2. The revolver could exceed its size | It stops at its limit. What is still missing is shown by year, and the return is marked as holding only if someone puts that money in. |
| 2. Peers without figures | Every multiple says how many companies it rests on, on *Range* too. |
| 2. Active case and table centres | Checked live in the workbook. |
| 3. Reported and recurring profit | A cost named as unusual stays in its reported year and leaves the average behind future years. |
| 3. Return on new investment | It follows the cost of capital when that is edited. |
| 3. Exit share count | Each method counts the options that its own value puts in the money. Banks too. |
| 4. Payables | Trade payables only, in every column. Where a quarter gives a wider total, the annual figure is used, with a note. |
| 4. Trademarks | Their own line, held flat. |
| 4. Two cash flows, one label | Each has its own name, and the steps between them are shown. |
| 4. Merger cash | Cash and liquid securities above the minimum. Stakes in other companies are not spent. |
| 4. Integration timing | The yearly shares are added up, and the note says that anything but 100% leaves cost out or counts it twice. |
| 5. Band width beside coverage | A Width column in the hindcast. |
| 5. Growth and margin from different years | Measured on the same years. |
| 5. Failed draws, trials and seed | On the *Risk* tab. |
| 6. Slopes on complete models | Tested against nudges to every assumption of KO, DAL and JPM. |
| 6. Two requests for one page | Fetched once. Writes and reads of saved pages are locked, with a test. |

## Tested, and left as it was

**Three-year average margins.** The review asked for a last-year benchmark and a median. Eleven more rules, in all, were tried on 23 companies,
with years after 2017 kept aside. For whole years ahead, none wins in both periods. For the months left, carrying on this year's margin was closer
on average in both, by 1.0 and 0.8 points, but on the later years that could be chance, and it is the wrong way for Coca-Cola, whose fourth quarter
fell short of its first nine months in 13 of 14 years. The default stays. [Everything tried](../margins.md).

## Not taken

| Suggestion | Why |
|---|---|
| Volume, price, currency and portfolio drivers | They are not in tagged filings. Typing them from memory would break the rule that every figure is real. |
| Removing unusual costs by itself | Tags do not mark them reliably. Fairlife's 3,109 has none. A person has to say. |
| A normalized exit multiple | It would be a judgement without a source. The label now says the multiple is what the market pays today, not a view of what it should. |

## Still open

- A bootstrapped curve for loan rates in place of par yields, and pivoted QR for the five-factor regression. The first is labelled an approximation.
- A date for each saved market figure, sources for the steps behind peers' figures, and a mode that ignores the user's cache.
- A fuller Summary, with the case selector on it. This is the fourth stage.
- Tests on every pull request.

## Closed since

- Edits kept across a refresh. `tieout refresh FILE.xlsx` reads them back from a workbook and `tieout check FILE.xlsx` says what else was changed: the Excel plan's fifth stage.

## In Excel

After these changes KO, DAL and JPM were opened in Excel for Mac, changed, saved and compared with the Python check: 6,288, 6,118 and 1,505
figures, none apart by more than one part in a billion. On Delta's Downside the Summary named both broken covenants and the years they first
broke, and a cash gap that starts in FY28E and reaches $14.2bn. Excel refused a 120% tax rate. One label was too long for its column and was shortened afterwards.

## What is left to argue

The $47 between $46.15 and the share price is still the question to answer. Naming fairlife closes $4 of it. The rest is a view of the business, which
the program shows room for and does not supply.
