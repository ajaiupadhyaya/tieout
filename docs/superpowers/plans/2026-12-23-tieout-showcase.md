# Tieout showcase plan

> Milestone 5 of [the design](../specs/2026-12-23-tieout-design.md): formatted Excel export, benchmarks, README, demo recording.

**Goal:** someone who has never built the project can judge it from the repository page and one workbook.

**Approach:** the workbook is laid out from the same `Sheet`s the screens use, so the two cannot disagree. Each cell of the
model has one home; anywhere else it appears is a link. The checker reads the file people open, not a special one.

## Global constraints

- Real data only. No number in the README, benchmarks or demo that was not produced by a command in the repository.
- Every model formula stays live. Anything that cannot be a formula is labelled as a copy from the app.
- Nothing published outside the private repository. No personal details in files, workbook properties or pictures.
- Commit only when asked.

## Review focus

- A company with missing figures, a loss, no peers, or no target: no broken reference, and `#N/A` stays readable.
- A bank: fewer tabs, no industrial wording.
- A ticker or company name with characters Excel treats specially.
- Sensitivity tables after the user edits an assumption.
- A workbook opened in Excel itself: no repair prompt, no circular-reference warning, same answers.

## Tasks

- [x] **1. Formula text** (`crates/models/src/export/formula.rs`). `text(e: &Expr, at: &dyn Fn(CellId) -> Spot, here: usize) -> String`.
  Brackets only where precedence needs them; neighbouring cells add with `SUM(a:b)`. Excel binds a leading minus tighter than `^`.
- [x] **2. Places** (`export/place.rs`). `place(&Book) -> Book of pages`, one home per cell; assumptions live on Value first; whatever has
  no screen goes to Workings. Test: every cell has exactly one home, and every percentile runs over neighbouring cells.
- [x] **3. Workbook** (`export.rs`). Summary with headline, eight-year table, chart, checks and notes; a tab per screen; Sources with a
  link to each filing. Blue for typed and filed figures, a pale fill for assumptions, black formulas, green links.
- [x] **4. Sensitivity tables** as real Excel data tables on Value; the football field reads its DCF ends from them.
- [x] **5. Checker** reads all tabs, recalculates links and data tables too, and matches the engine to 1e-9 for all 46 workbooks.
- [x] **6. Excel itself:** open, recalculate, compare.
- [x] **7. Benchmarks:** `speed` measures the four targets of the design, start-up included, and writes `docs/benchmarks.md`.
- [x] **8. Demo:** `docs/record.py` drives the release build offline and writes the pictures and `docs/images/demo.gif`.
- [x] **9. README** and a sample workbook, `docs/example/KO.xlsx`.
- [x] **10.** All tests and checks, independent review, one fix pass.

## Changed on the way

- **Circuit breaker.** An error typed in Excel stays in the interest loop after it is undone. Summary now has a switch that restarts the loop.
- **Validation** on every assumption cell, so text cannot be typed where a number belongs.
- **Checks** call the model broken, not "not applicable", when it is full of errors; a new first check asks whether the value is a number.
- **`tieout export`** loads the peers the app would propose. Before, its Peers tab was empty.
- **Excel test** covers Coca-Cola with peers, JPMorgan and Ford without its debt.

## What the review found, and what was done

- The sensitivity tables were headed by rates, so they and the football field stayed behind when a lever changed in Excel. They now step
  away from the plan through three cells of their own, which the formulas add to the levers.
- A missing value inside a table carried its own `NA()` formula. It is now a value only, so Excel can fill it once the figure is typed.
- Figures changed in the app kept their old source note. They now say what they were, and the summary counts them.
- "100,000 futures of the whole model" overstated it: a run covers the forecast and its value, not peers or deals. The design's target is
  read that way, and the wording is corrected.
- The checker accepted a missing answer, formulas inside a table, and words it did not read. It now refuses all three, moves each lever
  itself, and covers a 47th workbook, Ford without its debt.
- A loss put the higher value first on the range tab, and its chart could not draw below zero. Both are fixed.
- Left as it is: the balance checks allow a flat $5 million of rounding, which is generous for a very small company.
