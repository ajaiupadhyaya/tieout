# Can the forecast learn from other companies?

Tieout's usual defaults carry a company's own last three years forward. This tests a forecaster that learned from 13458 annual
reports of 1496 companies what tends to follow a report like the latest one. It is ten signals times ten weights for each year ahead,
so every forecast can be taken apart. Use it with `--learned`.

Written by `cargo run --release -p tieout-models --example train -- crates/models/data/panel.tsv.gz docs/forecaster.md crates/models/src/learned.tsv`.
The reports were gathered by the example `gather`.

- **Companies.** The 1,500 with the most assets on SEC's lists for the end of 2010, 2013, 2016, 2019 and 2022, without banks, insurers and
  REITs. Taking them from today's list would leave out those that failed or were bought. A company counts from the first list it is on.
- **Only what was public.** Every report is read as it stood on its filing day, results are as first reported, and each forecast uses weights
  fitted on results filed before its year began.
- **Years kept aside.** How to learn was chosen on results filed by the end of 2018. Reports filed later are only scored.
- **Scored.** Companies with sales of $250 million or more at the time. The mean miss is taken within each company first, so none counts for more.
  Sales misses are the log of forecast over actual, which treats twice and half alike.
- **The rule, set before the kept years were scored.** It may become the default only if it is closer on average than both the usual defaults and
  no change, by more than chance explains, and closer for most companies.

Three things were changed after the first look at the kept years, and none of them turned the result. One forecast now counts for at most 100% on sales
and 50 points on margin, because a few filings are read wrongly and those few decided the mean of margins; without the limit the learned forecast
was ahead of the defaults by 3.3% and 7.1 points. Yearly growth now follows a steady path, because years fitted apart jumped about. The tables by size and margin were added.

## Choosing how to learn, on results filed by 2018

| Misses made least | Pull to nothing | Sales miss | Margin miss | Forecasts |
|---|---:|---:|---:|---:|
| Plain | 0.01 | 15.62 | 6.94 | 6282 |
| Plain | 0.1 | 15.70 | 6.98 | 6282 |
| Squared | 1 | 15.64 | 7.02 | 6282 |
| Squared | 0.3 | 15.64 | 7.05 | 6282 |
| Squared | 3 | 15.86 | 7.04 | 6282 |
| Squared | 0.1 | 15.76 | 7.09 | 6282 |
| Plain | 0.3 | 15.92 | 7.03 | 6282 |
| Squared | 0.01 | 15.89 | 7.15 | 6282 |
| Plain | 1 | 16.19 | 7.08 | 6282 |
| Plain | 3 | 16.33 | 7.11 | 6282 |

For comparison: No change 16.41 and 7.12; Tieout's defaults 17.39 and 7.76; The typical company 16.43 and 7.12

Chosen: Plain, 0.01. All of it took 0.4 s.

## Reports filed after 2018: 19789 forecasts, 1079 companies

**Sales: mean miss, % (log scale)**

| Forecast | 1 year | 2 years | 3 years | 4 years | 5 years | All | Median miss |
|---|---:|---:|---:|---:|---:|---:|---:|
| No change | 13.84 | 22.22 | 27.66 | 31.75 | 35.91 | 22.21 | 16.02 |
| Tieout's defaults | 15.44 | 25.41 | 29.75 | 30.10 | 32.17 | 23.50 | 15.75 |
| The typical company | 13.28 | 20.83 | 24.99 | 27.86 | 31.16 | 20.39 | 13.59 |
| Learned | 13.08 | 20.83 | 25.00 | 28.08 | 31.67 | 20.41 | 13.54 |
| Learned by 2018, never again | 13.09 | 21.43 | 25.98 | 28.84 | 32.24 | 20.84 | 13.88 |

- Closer than "No change" by 1.80, from 1.51 to 2.09; closer for 628 of 1079 companies.
- Closer than "Tieout's defaults" by 3.09, from 2.67 to 3.52; closer for 746 of 1079 companies.
- Closer than "The typical company" by -0.02, from -0.23 to 0.19; closer for 437 of 1079 companies.

| Results filed in | No change | Tieout's defaults | The typical company | Learned | Forecasts |
|---|---:|---:|---:|---:|---:|
| 2020 | 9.40 | 11.33 | 9.54 | 9.48 | 782 |
| 2021 | 20.46 | 23.57 | 21.08 | 20.80 | 1585 |
| 2022 | 23.35 | 22.18 | 21.15 | 21.24 | 2355 |
| 2023 | 26.78 | 24.15 | 23.67 | 23.64 | 3140 |
| 2024 | 23.50 | 23.98 | 20.82 | 21.13 | 3911 |
| 2025 | 22.93 | 25.08 | 20.73 | 20.86 | 4010 |
| 2026 | 23.15 | 25.66 | 20.81 | 20.78 | 4006 |

| Sales at the time | No change | Tieout's defaults | The typical company | Learned | Closer than the defaults for | Than no change for |
|---|---:|---:|---:|---:|---:|---:|
| Under $2 billion | 30.42 | 30.07 | 28.16 | 27.74 | 175 of 270 | 160 |
| $2 to 10 billion | 23.55 | 24.70 | 21.74 | 21.53 | 450 of 674 | 410 |
| $10 to 40 billion | 22.41 | 25.53 | 20.99 | 21.52 | 236 of 342 | 182 |
| $40 billion and over | 20.32 | 23.45 | 18.52 | 20.19 | 62 of 97 | 50 |

| Margin at the time | No change | Tieout's defaults | The typical company | Learned | Closer than the defaults for | Than no change for |
|---|---:|---:|---:|---:|---:|---:|
| A loss | 33.36 | 36.22 | 31.96 | 33.49 | 248 of 402 | 164 |
| Up to 10% | 20.90 | 23.85 | 19.65 | 20.23 | 387 of 619 | 335 |
| 10 to 25% | 20.08 | 21.34 | 18.21 | 17.94 | 447 of 675 | 431 |
| Over 25% | 23.42 | 25.35 | 21.78 | 21.90 | 168 of 254 | 154 |

**Margin: mean miss, points of sales**

| Forecast | 1 year | 2 years | 3 years | 4 years | 5 years | All | Median miss |
|---|---:|---:|---:|---:|---:|---:|---:|
| No change | 7.87 | 9.41 | 9.58 | 9.63 | 9.79 | 9.18 | 3.71 |
| Tieout's defaults | 9.03 | 9.84 | 9.96 | 9.84 | 9.61 | 9.86 | 4.18 |
| The typical company | 7.87 | 9.40 | 9.57 | 9.63 | 9.78 | 9.18 | 3.71 |
| Learned | 7.67 | 8.91 | 8.82 | 8.98 | 9.20 | 8.74 | 3.76 |
| Learned by 2018, never again | 7.65 | 8.92 | 9.04 | 9.07 | 9.31 | 8.80 | 3.76 |

- Closer than "No change" by 0.44, from 0.35 to 0.54; closer for 702 of 1079 companies.
- Closer than "Tieout's defaults" by 1.12, from 0.87 to 1.37; closer for 657 of 1079 companies.
- Closer than "The typical company" by 0.44, from 0.34 to 0.54; closer for 702 of 1079 companies.

| Results filed in | No change | Tieout's defaults | The typical company | Learned | Forecasts |
|---|---:|---:|---:|---:|---:|
| 2020 | 5.51 | 6.48 | 5.52 | 5.35 | 782 |
| 2021 | 10.05 | 10.27 | 10.05 | 9.81 | 1585 |
| 2022 | 8.15 | 8.04 | 8.13 | 7.59 | 2355 |
| 2023 | 8.74 | 9.40 | 8.74 | 8.23 | 3140 |
| 2024 | 8.61 | 9.43 | 8.60 | 8.19 | 3911 |
| 2025 | 8.84 | 9.19 | 8.83 | 8.31 | 4010 |
| 2026 | 8.68 | 9.34 | 8.68 | 8.16 | 4006 |

| Sales at the time | No change | Tieout's defaults | The typical company | Learned | Closer than the defaults for | Than no change for |
|---|---:|---:|---:|---:|---:|---:|
| Under $2 billion | 16.71 | 17.76 | 16.70 | 15.70 | 168 of 270 | 168 |
| $2 to 10 billion | 9.37 | 9.89 | 9.36 | 8.81 | 406 of 674 | 425 |
| $10 to 40 billion | 7.03 | 6.92 | 7.03 | 6.67 | 193 of 342 | 210 |
| $40 billion and over | 4.92 | 5.03 | 4.91 | 4.85 | 57 of 97 | 55 |

| Margin at the time | No change | Tieout's defaults | The typical company | Learned | Closer than the defaults for | Than no change for |
|---|---:|---:|---:|---:|---:|---:|
| A loss | 22.72 | 17.98 | 22.68 | 19.03 | 189 of 402 | 304 |
| Up to 10% | 7.99 | 8.56 | 7.98 | 7.74 | 362 of 619 | 325 |
| 10 to 25% | 7.43 | 8.59 | 7.43 | 7.37 | 424 of 675 | 347 |
| Over 25% | 11.68 | 12.71 | 11.70 | 10.86 | 157 of 254 | 148 |

## What it learned by the end of 2025

Effect of one standard deviation more of each signal, one and five years ahead.

| Signal | Mean | Deviation | Growth, 1 year | Growth, 5 years | Margin, 1 year | Margin, 5 years |
|---|---:|---:|---:|---:|---:|---:|
| Growth last year | 0.061 | 0.162 | +3.60 | +4.65 | +0.23 | +0.25 |
| Growth a year, last three years | 0.061 | 0.108 | -0.56 | +4.09 | -0.33 | -0.47 |
| Operating margin | 0.116 | 0.156 | +0.24 | +3.48 | -1.65 | -3.59 |
| Margin above its three-year average | 0.002 | 0.066 | -0.37 | +0.34 | -1.48 | -1.48 |
| Margin gained last year | 0.000 | 0.076 | +0.84 | +0.47 | -0.03 | -0.20 |
| Size: log of sales in $ billions | 1.846 | 1.217 | -0.35 | -2.34 | -0.21 | -0.40 |
| Capital expenditure ÷ sales | 0.076 | 0.104 | +0.17 | -2.19 | +0.75 | +1.17 |
| Capital expenditure beyond depreciation ÷ sales | 0.001 | 0.091 | -0.06 | +0.81 | -0.69 | -1.24 |
| Research and development ÷ sales | 0.030 | 0.065 | +1.17 | +5.01 | +0.48 | +1.35 |
| Spent on acquisitions ÷ sales | 0.036 | 0.093 | +1.39 | +2.24 | -0.06 | +0.15 |
| Start | | | +4.05 | +17.93 | +0.57 | +0.75 |

16 sets of weights fitted in 935 ms; a forecast takes 162 ns, on a cloud machine with four cores.

## In the app

The hindcast of the 16 companies in the test data, through the whole model, for reports filed after 2018. Mean miss of each.

| | Sales: no change | Defaults | Learned | Margin: no change | Defaults | Learned |
|---|---:|---:|---:|---:|---:|---:|
| AAPL | 19.8 | 18.1 | 17.5 | 3.2 | 3.4 | 6.0 |
| CAT | 19.1 | 23.6 | 19.1 | 3.9 | 3.1 | 3.3 |
| COST | 25.1 | 10.6 | 24.3 | 0.3 | 0.3 | 0.3 |
| DAL | 50.7 | 58.3 | 52.6 | 25.4 | 23.5 | 25.0 |
| F | 16.5 | 21.4 | 18.1 | 3.7 | 3.7 | 3.5 |
| GOOGL | 40.6 | 10.0 | 31.1 | 5.3 | 5.4 | 6.6 |
| HCA | 17.6 | 8.1 | 15.4 | 2.3 | 1.9 | 2.6 |
| HD | 16.5 | 13.3 | 14.8 | 1.0 | 1.3 | 0.9 |
| KO | 17.2 | 21.2 | 15.4 | 2.5 | 2.9 | 2.6 |
| MSFT | 35.0 | 7.0 | 25.6 | 4.3 | 7.4 | 11.2 |
| NFLX | 35.4 | 19.5 | 23.6 | 6.5 | 9.1 | 8.7 |
| NUE | 30.7 | 35.1 | 34.1 | 9.2 | 8.3 | 7.9 |
| PFE | 33.7 | 48.6 | 34.8 | 14.2 | 12.2 | 13.4 |
| UNP | 9.7 | 11.7 | 9.3 | 1.9 | 2.2 | 4.9 |
| WMT | 12.8 | 5.4 | 15.3 | 0.4 | 0.4 | 0.4 |
| XOM | 29.2 | 35.8 | 35.2 | 11.4 | 9.0 | 9.7 |
| **Mean** | 25.6 | 21.7 | 24.1 | 6.0 | 5.9 | 6.7 |

Learned was closer than the defaults on sales for 9 of 16, and on margin for 5.

## What was decided

**It passes the rule, on sales and on margin, and it is a switch for now, not the default.** Three things speak for a person deciding:

- It changes every valuation, mostly down, because it expects high margins and fast growth to fade.
- On the 16 companies in the test data it was worse than the defaults on average, on both measures. Those were picked by hand among today's successful
  companies, for which fading is the wrong guess more often. That is a small and favourable sample, but it is what the app ships with.
- The peers saved with the app were forecast with the usual defaults and would have to be fetched again.

**What it does not show.** On sales it is no better than one growth path for everyone, "the typical company". What helps there is not carrying the past
three years forward, rather than the signals. On margin the signals do help, by about half a point, but the median miss is no smaller than that
of no change: the gain is in the large misses. Companies that were bought or failed have no later report to be scored on, for any of the forecasts.
Years overlap and share the same shocks, so the ranges are narrower than they should be.

Months left of a part-reported year keep their usual defaults, because only whole years were tested. Banks are not covered.
