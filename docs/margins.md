# Which margin should a forecast start from?

The forecast takes each cost as its average share of revenue over the last three years. This tests that rule against
others on the 23 companies in the test data. Every guess uses only what had been filed by its day, and is measured
against the year as first reported. Figures are the mean miss in points of revenue, averaged over companies.
Banks are measured on pre-tax margin, the others on operating margin.

Written by `cargo run --release -p tieout-models --example margins -- docs/margins.md`.

## Whole years ahead (1006 guesses)

**Years up to 2017, on which the rules are compared**

| Rule | 1 year | 2 years | 3 years | 4 years | 5 years | Mean | Closer than the average for |
|---|---:|---:|---:|---:|---:|---:|---:|
| Average of three years (used) | 3.1 | 4.1 | 5.2 | 5.8 | none | 4.55 |  |
| Last year | 2.6 | 3.5 | 4.6 | 6.0 | none | 4.17 | 15 of 19 |
| Last year, fading to the average | 2.6 | 3.4 | 4.8 | 5.9 | none | 4.17 | 16 of 19 |
| Halfway between the two | 2.7 | 3.4 | 4.8 | 5.9 | none | 4.19 | 17 of 19 |
| Median of five years | 4.4 | 5.5 | 6.0 | 6.8 | none | 5.67 | 4 of 19 |

**Years after 2017, kept aside to confirm**

| Rule | 1 year | 2 years | 3 years | 4 years | 5 years | Mean | Closer than the average for |
|---|---:|---:|---:|---:|---:|---:|---:|
| Average of three years (used) | 5.1 | 5.6 | 6.1 | 6.9 | 7.4 | 6.22 |  |
| Last year | 5.4 | 6.5 | 6.3 | 7.3 | 8.2 | 6.73 | 10 of 23 |
| Last year, fading to the average | 5.4 | 6.1 | 6.0 | 6.9 | 7.4 | 6.36 | 14 of 23 |
| Halfway between the two | 5.1 | 5.8 | 6.0 | 6.9 | 7.7 | 6.31 | 15 of 23 |
| Median of five years | 5.0 | 5.6 | 6.0 | 6.8 | 7.3 | 6.14 | 9 of 23 |

## The months left of a year, after a quarterly report (865 guesses)

**Years up to 2017, on which the rules are compared**

| Rule | 9 months left | 6 months left | 3 months left | Mean | Closer than the average for |
|---|---:|---:|---:|---:|---:|
| Average of three years (used) | 4.1 | 4.8 | 6.2 | 5.03 |  |
| Last year | 3.5 | 4.1 | 5.5 | 4.38 | 15 of 20 |
| This year so far | 3.4 | 3.8 | 5.0 | 4.08 | 17 of 20 |
| Halfway from average to this year so far | 3.6 | 4.0 | 5.3 | 4.28 | 17 of 20 |
| Same months last year | 3.6 | 4.5 | 6.1 | 4.72 | 13 of 20 |
| Same months, and half the change so far | 3.5 | 4.3 | 6.1 | 4.63 | 15 of 20 |
| Same months, and the change so far | 4.2 | 4.9 | 6.3 | 5.14 | 12 of 20 |
| Last year, and the change so far | 3.7 | 3.9 | 4.8 | 4.10 | 16 of 20 |

**Years after 2017, kept aside to confirm**

| Rule | 9 months left | 6 months left | 3 months left | Mean | Closer than the average for |
|---|---:|---:|---:|---:|---:|
| Average of three years (used) | 5.9 | 5.8 | 6.4 | 6.05 |  |
| Last year | 6.3 | 6.4 | 7.0 | 6.59 | 11 of 23 |
| This year so far | 5.0 | 4.7 | 6.0 | 5.26 | 16 of 23 |
| Halfway from average to this year so far | 4.8 | 4.6 | 5.4 | 4.92 | 19 of 23 |
| Same months last year | 6.9 | 6.6 | 7.0 | 6.81 | 9 of 23 |
| Same months, and half the change so far | 6.3 | 6.1 | 6.6 | 6.34 | 14 of 23 |
| Same months, and the change so far | 7.2 | 7.0 | 7.6 | 7.25 | 11 of 23 |
| Last year, and the change so far | 6.1 | 5.5 | 6.0 | 5.88 | 16 of 23 |

## Coca-Cola's fourth quarters

| Year | Actual | Average of three years | This year so far | Same months last year |
|---|---:|---:|---:|---:|
| 2012 | 19.1% | 24.1% | 23.5% | 17.5% |
| 2013 | 19.1% | 22.8% | 22.7% | 19.1% |
| 2014 | 13.3% | 22.0% | 23.5% | 19.1% |
| 2015 | 15.2% | 21.8% | 21.0% | 13.3% |
| 2016 | 14.4% | 20.9% | 22.4% | 15.2% |
| 2017 | 17.6% | 20.5% | 22.2% | 14.4% |
| 2018 | 23.2% | 20.5% | 28.5% | 16.7% |
| 2019 | 23.9% | 23.0% | 28.1% | 25.6% |
| 2020 | 27.2% | 25.2% | 27.3% | 23.9% |
| 2021 | 17.7% | 27.2% | 29.6% | 27.2% |
| 2022 | 20.5% | 27.0% | 26.9% | 17.7% |
| 2023 | 21.0% | 26.4% | 25.9% | 20.5% |
| 2024 | 23.5% | 25.6% | 20.5% | 21.0% |
| 2025 | 15.6% | 23.8% | 33.0% | 23.5% |

The average was too high in 11 of 14 years, and the year so far in 13.

## Could it be chance?

How much closer this year so far came than the average, in points, for the months left. The range holds nine of ten
results when the companies are drawn again at random, 10,000 times.

- Years up to 2017: 1.0, from 0.4 to 1.6
- Years after 2017: 0.8, from -0.1 to 1.7

## What was decided, 24 December 2026

**Later years keep the three-year average.** Rules that start from last year were closer on the early years, and lost that lead on
the later ones.

**The months left keep it too, for now.** This year so far was the closest rule on the early years, and it stayed closer on average
afterwards. On the later years that lead could still be chance, as the range above shows. It is also the wrong way for a company with a weak last quarter, such as Coca-Cola. The Stub screen shows
the same months of last year beside the forecast, and the ratios for the first year can be typed.

These companies are large and were chosen by hand, their years overlap, and they share the same shocks. The test says little about others.
