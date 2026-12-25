# Benchmarks

Written by the program that measures them, on 24 December 2026. Machine: Apple M2 Pro, 12 cores, macOS 26.7.3. rustc 1.93.0.

```bash
cargo build --release
cargo run --release -p tieout-tui --example speed -- docs/benchmarks.md
```

## Against the targets

The targets were set in the design, before anything was built.

| | Target | Measured, median |
|---|---|---|
| Edit an assumption, new value | under 1 ms | 32 µs |
| Key press to finished frame | under 16 ms | 5.9 ms |
| Start from saved data | under 200 ms | 37 ms |
| 100,000 futures of the forecast and its value | under 1 s | 13 ms |

## Everything measured

| | Median | 99th percentile | Runs |
|---|---|---|---|
| Edit terminal growth, value recomputed | 25 µs | 31 µs | 20000 |
| Edit growth in every year, value recomputed | 32 µs | 33 µs | 20000 |
| Recompute every cell from nothing | 33 µs | 36 µs | 2000 |
| 100,000 futures of the forecast and its value | 13 ms | 14 ms | 40 |
| Value screen, 100 × 30: key press to finished frame | 5.9 ms | 6.1 ms | 1000 |
| Value screen, 140 × 40: key press to finished frame | 5.9 ms | 6.0 ms | 1000 |
| Value screen, 240 × 70: key press to finished frame | 6.0 ms | 6.1 ms | 1000 |
| Buyout screen with six peers: the same | 178 µs | 190 µs | 500 |
| Range screen: change of case to finished frame | 370 µs | 382 µs | 500 |
| Credit screen: key press to finished frame | 188 µs | 223 µs | 200 |
| Simulation screen, 20,000 futures: the same | 6.7 ms | 6.9 ms | 200 |
| Options screen: the same | 1.1 ms | 1.1 ms | 200 |
| Hindcast: a model for each of 17 annual reports | 105 ms | 110 ms | 25 |
| Whole model built, with six peers and a target | 3.2 ms | 3.4 ms | 100 |
| Excel workbook written, 20,000 futures included | 87 ms | 89 ms | 25 |
| Start the program, load Coca-Cola from the data shipped with it, print its valuation, exit | 37 ms | 38 ms | 60 |

## Threads

100,000 runs of the model with growth and the discount rate varied, no random draws. The machine's cores are not all equally fast.

| Threads | Time | Against one |
|---|---|---|
| 1 | 41 ms | 1.0× |
| 2 | 21 ms | 2.0× |
| 4 | 11 ms | 3.8× |
| 8 | 5.6 ms | 7.4× |
| 12 | 4.9 ms | 8.5× |

## Method

- Coca-Cola's model: 2348 cells, or 3020 with six peers and a company to buy. Real filings, the ones shipped with the app or its tests.
- An edit recomputes only what depends on it: 778 cells for a change to growth in every year. Loops, such as interest on average debt, are solved again each time.
- A frame is the whole path from key press to a finished screen in memory. The time the terminal takes to paint it is not included.
- The value screen's frame includes the sensitivity chart, the 25-cell grid and the reverse DCF, recomputed on each key press.
- Start-up is a new process each time, after one unmeasured run, so the operating system has the program in memory.
- With fewer than 100 runs, the 99th percentile is close to the slowest run.
