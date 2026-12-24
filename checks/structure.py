"""Checks how each workbook is built, not what it says: the rules a banker would hold it to.

No circular references, no hidden rows or tabs, one formula along every row, no numbers
buried in formulas, no nested IFs, nothing too long to read, and the same year in the same
column on every tab. A table with a row for each company is read downwards instead. A cell
that breaks the rule for a reason is marked with a dotted line on its left, and a row of
years may have two of those: one where it starts and one where it ends.

Run:  uv run --with openpyxl python checks/structure.py FILE.xlsx|FOLDER [--list]
"""

import re
import sys
import zipfile
from collections import Counter
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

import openpyxl
from openpyxl.utils import column_index_from_string, get_column_letter, range_boundaries
from openpyxl.worksheet.formula import DataTableFormula

LONGEST = 150
# Zero and one mean only themselves. Halving makes an average, a line needs more than two
# points, and a year has 365 days: those numbers may stand there and nowhere else. The two
# numbers AGGREGATE starts with name what it does, and its last a percentile, which the label gives.
PLAIN = {0.0, 1.0}
USUAL = r"/2(?![\d.])|>2(?![\d.])|[*/]365(?![\d.])"
# What a number may look like: typed in, or copied from the app. Black and green are for formulas.
TYPED, COPIED, INPUT = "FF0000FF", "FF857F74", "FFFFF5D6"
CELL = r"(?:([A-Za-z]+)!)?(\$?)([A-Z]{1,3})(\$?)(\d+)"
YEAR = re.compile(r"FY\d\dE?")
# Tabs with a history of their own, older than the forecast tabs show.
OWN_YEARS = {"Filings"}
# A tab that shows parts of a year side by side, which no row of years can.
PARTS = {"Stub"}


def bare(formula):
    """The formula without the words in it."""
    return re.sub(r'"[^"]*"', '""', formula)


def relative(formula, row, col):
    """The formula as Excel copies it: the same text in two cells means the same formula."""
    def one(m):
        tab, fixed_col, letters, fixed_row, number = m.groups()
        c, r = column_index_from_string(letters), int(number)
        return f"{tab or ''}!{'C' + str(c) if fixed_col else f'C[{c - col}]'}{'R' + str(r) if fixed_row else f'R[{r - row}]'}"
    return re.sub(CELL, one, bare(formula))


def cells_in(formula, tab):
    """Every cell a formula reads, with ranges spelled out."""
    text, out = bare(formula), []
    for m in re.finditer(CELL + r"(?::\$?([A-Z]{1,3})\$?(\d+))?", text):
        left, top = column_index_from_string(m[3]), int(m[5])
        right, bottom = (column_index_from_string(m[6]), int(m[7])) if m[6] else (left, top)
        out += [(m[1] or tab, r, c) for r in range(top, bottom + 1) for c in range(left, right + 1)]
    return out


def nested(formula):
    """Whether an IF holds another IF."""
    depth, open_ifs = 0, []
    for m in re.finditer(r"([A-Z]+)?\(|\)", bare(formula)):
        if m[0] == ")":
            depth -= 1
            if open_ifs and open_ifs[-1] == depth:
                open_ifs.pop()
        else:
            if m[1] == "IF":
                if open_ifs:
                    return True
                open_ifs.append(depth)
            depth += 1
    return False


def loops(graph):
    """Cells that are part of a loop."""
    left = {k: len([d for d in v if d in graph]) for k, v in graph.items()}
    users = {}
    for k, v in graph.items():
        for d in v:
            users.setdefault(d, []).append(k)
    ready = [k for k, n in left.items() if n == 0]
    while ready:
        k = ready.pop()
        del left[k]
        for u in users.get(k, ()):
            if u in left:
                left[u] -= 1
                if left[u] == 0:
                    ready.append(u)
    return list(left)


def marked(cell):
    return cell.border.left is not None and cell.border.left.style == "dotted"


def is_link(formula):
    """Whether it only shows a cell of another tab."""
    return re.fullmatch("=" + CELL, formula) is not None and "!" in formula


def turned(cells, row, col):
    """Whether a column of links reads along a row: one cell further right for every cell further down."""
    def reads(r):
        m = re.fullmatch("=" + CELL, cells[r, col][0].value) if (r, col) in cells else None
        return m and (m[1], int(m[5]), column_index_from_string(m[3]) - r)
    return reads(row) and reads(row) in (reads(row - 1), reads(row + 1))


def out_of_step(cells, years):
    """Cells whose formula is not that of their neighbours, though nothing says so.

    Under a year, the formula has to be the one to the left. In any other table it has to
    be that of some neighbour: the company above or below, or the figure beside it. What is
    left open for someone to type, a missing figure on an input's colour, is passed over. A row
    with one formula belongs to a list of single figures, which have nothing in common."""
    in_row = Counter(row for row, _ in cells)
    open_ones = {at for at, (cell, *_) in cells.items() if is_input(cell) and cell.value == "=NA()"}

    def beyond(row, col, by):
        row += by
        while (row, col) in open_ones:
            row += by
        return row, col
    for (row, col), (cell, same, link) in cells.items():
        if marked(cell) or in_row[row] == 1 or (row, col) in open_ones or turned(cells, row, col):
            continue
        if years.get((row, col)):
            near = [cells[k][1] for k in [(row, col - 1)] if k in cells]
        else:
            near = [] if link else [cells[k][1] for k in [(row, col - 1), (row, col + 1), beyond(row, col, -1), beyond(row, col, 1)] if k in cells]
        if near and same not in near:
            yield cell


def is_number(cell):
    return cell.data_type == "n" and cell.value is not None


def is_input(cell):
    return cell.fill.fill_type == "solid" and cell.fill.fgColor.rgb == INPUT


def breaks_off(timed):
    """Cells of a year where a row turns from formulas to numbers, or back, and nothing says so.

    An assumption says so itself, by its colour, and so does a copy or a limit in grey."""
    for (row, col), cell in timed.items():
        left = timed.get((row, col - 1))
        if left is None or is_number(left) == is_number(cell) or marked(cell) or COPIED in (left.font.color.rgb, cell.font.color.rgb):
            continue
        if not is_input(cell if is_number(cell) else left):
            yield cell


def names_in(formula):
    """Names used in place of cells."""
    left = re.sub(CELL + r"|(?:_xlfn\.)?[A-Z]+\(|\d+(?:\.\d*)?(?:E[+-]?\d+)?", " ", bare(formula))
    return re.findall(r"[A-Za-z_]\w*", left)


def patchwork(cells, years):
    """Rows of years that change their formula more than twice, marked or not."""
    marks = Counter(row for (row, col), (cell, *_) in cells.items() if years.get((row, col)) and marked(cell))
    return [row for row, n in marks.items() if n > 2]


def audit(path):
    """Every breach, as (rule, place, detail)."""
    book = openpyxl.load_workbook(path)
    out, graph, formulas, places = [], {}, 0, {}
    with zipfile.ZipFile(path) as z:
        if 'iterate="1"' in z.read("xl/workbook.xml").decode():
            out.append(("iteration", "workbook", "repeated calculation is switched on"))
        if any("vbaProject" in n or "externalLink" in n for n in z.namelist()):
            out.append(("contents", "workbook", "macros or links to other files"))
    for tab in book:
        if tab.sheet_state != "visible":
            out.append(("hidden", tab.title, "the tab"))
        out += [("hidden", f"{tab.title}!{r}", "row") for r, d in tab.row_dimensions.items() if d.hidden]
        out += [("hidden", f"{tab.title}!{c}", "column") for c, d in tab.column_dimensions.items() if d.hidden]
        cells, years, over, timed = {}, {}, {}, {}
        varied = {c for row in tab.iter_rows() for v in row if isinstance(v.value, DataTableFormula) for line in tab[v.value.ref] for c in line}
        # The figures a table with one lever follows stand beside it, each a link to its own place.
        followed = {(r, left - 1) for row in tab.iter_rows() for v in row if isinstance(v.value, DataTableFormula) and not v.value.r2
                    for left, top, _, bottom in [range_boundaries(v.value.ref)] for r in range(top, bottom + 1)}
        for row in tab.iter_rows():
            heads = {c.column: c.value for c in row[1:] if isinstance(c.value, str) and c.font.bold and c.data_type == "s"}
            over = heads or over
            for cell in row:
                v, at = cell.value, f"{tab.title}!{cell.coordinate}"
                if isinstance(v, str) and YEAR.fullmatch(v) and tab.title not in OWN_YEARS | PARTS and cell.font.bold:
                    places.setdefault(v, {}).setdefault(cell.column, at)
                in_time = tab.title not in PARTS and any(YEAR.fullmatch(h) for h in over.values())
                if is_number(cell) and cell not in varied and cell.font.color.rgb not in (TYPED, COPIED):
                    out.append(("typed over", at, f"{v} looks like a formula"))
                if in_time and cell.column > 1 and (is_number(cell) or cell.data_type == "f"):
                    timed[cell.row, cell.column] = cell
                if isinstance(v, DataTableFormula) or not (isinstance(v, str) and v.startswith("=") and cell.data_type == "f"):
                    continue
                formulas += 1
                graph[(tab.title, cell.row, cell.column)] = cells_in(v, tab.title)
                if len(v) > LONGEST:
                    out.append(("length", at, f"{len(v)} characters"))
                if nested(v):
                    out.append(("nested IF", at, v[:120]))
                if names_in(v):
                    out.append(("name", at, ", ".join(names_in(v))))
                numbers = re.sub(USUAL, "", re.sub(CELL, "A", re.sub(r"AGGREGATE\(16,6,([^,]+),[\d.]+\)|AGGREGATE\(1,6,", r"(\1", bare(v))))
                for x in re.findall(r"(?<![A-Z$\d.])\d+(?:\.\d+)?(?:E[+-]?\d+)?", numbers):
                    if float(x) not in PLAIN:
                        out.append(("constant", at, f"{x} in {v[:90]}"))
                cells[cell.row, cell.column] = (cell, relative(v, cell.row, cell.column), is_link(v) or (cell.row, cell.column) in followed and re.fullmatch("=" + CELL, v))
                years[cell.row, cell.column] = in_time
        out += [("row", f"{tab.title}!{c.coordinate}", c.value[:120]) for c in out_of_step(cells, years)]
        if tab.title not in OWN_YEARS:
            out += [("row", f"{tab.title}!{c.coordinate}", f"{c.value} beside {tab.cell(c.row, c.column - 1).value}") for c in breaks_off(timed)]
        if tab.title not in OWN_YEARS:  # what a company files, and so what is left over, changes with the years
            out += [("patchwork", f"{tab.title}!{r}", "changes its formula more than twice") for r in patchwork(cells, years)]
    out += [("loop", f"{t}!{get_column_letter(c)}{r}", "") for t, r, c in loops(graph)]
    for year, columns in places.items():
        if len(columns) > 1:
            out.append(("timeline", year, ", ".join(columns.values())))
    return path.name, formulas, out


if __name__ == "__main__":
    where = Path(sys.argv[1])
    files = sorted(p for p in where.glob("*.xlsx") if not p.name.startswith("~$")) if where.is_dir() else [where]
    if not files:
        raise SystemExit("no workbooks found")
    bad = 0
    with ProcessPoolExecutor(8) as pool:
        for name, formulas, breaches in pool.map(audit, files):
            bad += bool(breaches)
            said = ", ".join(f"{n} {rule}" for rule, n in Counter(b[0] for b in breaches).items()) or "sound"
            print(f"{name:20}{formulas:7} formulas  {said}")
            if "--list" in sys.argv:
                for b in breaches:
                    print("   ", *b, sep="  ")
    print(f"{len(files) - bad} of {len(files)} workbooks are built soundly")
    sys.exit(bad > 0)
