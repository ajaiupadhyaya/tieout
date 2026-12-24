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
| Edit an assumption, new value | under 1 ms | 27 µs |
| Key press to finished frame | under 16 ms | 4.8 ms |
| Start from saved data | under 200 ms | 37 ms |
| 100,000 futures of the forecast and its value | under 1 s | 14 ms |

## Everything measured

| | Median | 99th percentile | Runs |
|---|---|---|---|
| Edit terminal growth, value recomputed | 21 µs | 26 µs | 20000 |
| Edit growth in every year, value recomputed | 27 µs | 30 µs | 20000 |
| Recompute every cell from nothing | 28 µs | 29 µs | 2000 |
| 100,000 futures of the forecast and its value | 14 ms | 14 ms | 40 |
| Value screen, 100 × 30: key press to finished frame | 4.7 ms | 4.9 ms | 1000 |
| Value screen, 140 × 40: key press to finished frame | 4.8 ms | 4.8 ms | 1000 |
| Value screen, 240 × 70: key press to finished frame | 4.9 ms | 5.0 ms | 1000 |
| Buyout screen with six peers: the same | 175 µs | 190 µs | 500 |
| Range screen: change of case to finished frame | 205 µs | 217 µs | 500 |
| Credit screen: key press to finished frame | 187 µs | 193 µs | 200 |
| Simulation screen, 20,000 futures: the same | 6.6 ms | 6.8 ms | 200 |
| Options screen: the same | 1.0 ms | 1.1 ms | 200 |
| Hindcast: a model for each of 17 annual reports | 107 ms | 112 ms | 25 |
| Whole model built, with six peers and a target | 2.4 ms | 2.5 ms | 100 |
| Excel workbook written, 20,000 futures included | 70 ms | 71 ms | 25 |
| Start the program, load Coca-Cola from the data shipped with it, print its valuation, exit | 37 ms | 37 ms | 60 |

## Threads

100,000 runs of the model with growth and the discount rate varied, no random draws. The machine's cores are not all equally fast.

| Threads | Time | Against one |
|---|---|---|
| 1 | 48 ms | 1.0× |
| 2 | 25 ms | 1.9× |
| 4 | 13 ms | 3.7× |
| 8 | 6.5 ms | 7.3× |
| 12 | 5.6 ms | 8.5× |

## Method

- Coca-Cola's model: 2003 cells, or 2436 with six peers and a company to buy. Real filings, the ones shipped with the app or its tests.
- An edit recomputes only what depends on it: 633 cells for a change to growth in every year. Loops, such as interest on average debt, are solved again each time.
- A frame is the whole path from key press to a finished screen in memory. The time the terminal takes to paint it is not included.
- The value screen's frame includes the sensitivity chart, the 25-cell grid and the reverse DCF, recomputed on each key press.
- Start-up is a new process each time, after one unmeasured run, so the operating system has the program in memory.
- With fewer than 100 runs, the 99th percentile is close to the slowest run.
