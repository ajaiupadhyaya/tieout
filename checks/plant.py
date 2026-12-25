"""Proves that the two checkers see what they are there to see.

Takes one sound workbook, plants one fault at a time in a copy, and runs the checker on it.
Every fault has to be found, under the right name, and the untouched copy has to pass.

Run:  uv run --with openpyxl python checks/plant.py FOLDER [COMPANY]
"""

import re
import shutil
import sys
import tempfile
import zipfile
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

import openpyxl
from openpyxl.styles import Border, Font, Side

sys.path.insert(0, str(Path(__file__).parent))
import structure
import verify


# --- How a workbook is built ---------------------------------------------------------

def spot(book, tab, label, year):
    """The cell of a line in a year, on a tab."""
    sheet, col = book[tab], None
    for row in sheet.iter_rows():
        col = next((c.column for c in row[1:] if c.value == year), col)
        if row[0].value == label and col:
            return sheet.cell(row[0].row, col)
    raise SystemExit(f"no {label} in {year} on {tab}")


def single(book, tab, label):
    return next(row[1] for row in book[tab].iter_rows() if row[0].value == label)


def first_peer(book, tab, part, col):
    """A figure of the first peer in one part of a tab: the row after this company's own."""
    rows = list(book[tab].iter_rows())
    return rows[next(i for i, r in enumerate(rows) if r[0].value == part) + 2][col]


def mark(cell):
    cell.border = Border(left=Side(style="dotted"))


def unanchored(b):
    c = spot(b, "Forecast", "Revenue", "FY28E")
    c.value = c.value.replace("$", "")


def typed_over(b):
    c = spot(b, "Forecast", "Operating income", "FY28E")
    c.value += "+1-1"


def frozen(b):
    """One year of a line, turned into the number it showed."""
    spot(b, "Forecast", "Operating income", "FY28E").value = 13888.7


def frozen_row(b):
    """A whole line of numbers, so that no neighbour gives it away."""
    for y in ("FY26E", "FY27E", "FY28E", "FY29E", "FY30E"):
        spot(b, "Forecast", "Revenue", y).value = 52073.4


def broken_off(b):
    """A line that goes on as typed numbers, in the colour of typed numbers."""
    c = spot(b, "Forecast", "Operating income", "FY29E")
    c.value, c.font = 14223.9, Font(name=c.font.name, size=c.font.size, color=structure.TYPED)


def doubled(b):
    single(b, "Value", "Enterprise value").value += "*2"


def a_year_of_days(b):
    single(b, "Value", "Enterprise value").value += "+365"


def named(b):
    single(b, "Value", "Enterprise value").value += "+Growth_rate"


def circular(b):
    c = spot(b, "Interest", "Pre-tax income", "FY27E")
    c.value += f"+0*Forecast!{spot(b, 'Forecast', 'Net income', 'FY27E').coordinate}"


def buried(b):
    c = single(b, "Value", "Enterprise value")
    c.value += "*1.07"


def long(b):
    c = single(b, "Value", "Enterprise value")
    c.value += "+0" * 80


def nested(b):
    c = single(b, "Value", "Enterprise value")
    c.value = f"=IF(1>0,IF(1>0,{c.value[1:]},0),0)"


def shifted(b):
    spot(b, "Credit", "Revenue", "FY28E")  # there is a timeline
    row = next(r for r in b["Credit"].iter_rows() if any(c.value == "FY28E" for c in r))
    for c in reversed(row[1:]):
        if c.value:
            c.offset(0, 1).value, c.offset(0, 1).font = c.value, c.font.copy()


def patched(b):
    for y in ("FY27E", "FY28E", "FY29E"):
        c = spot(b, "Forecast", "Operating income", y)
        c.value += "+0" * int(y[3])
        mark(c)


def case_typed_over(b):
    """What the case on show gives, turned into the number it gave."""
    single(b, "Cases", "Growth, every year").value = 0.0


def case_chosen_apart(b):
    """One year of a line that picks its case with a formula of its own."""
    c = next(c for row in b["Cases"].iter_rows() for c in row[2:] if c.data_type == "f" and "INDEX(" in str(c.value) and row[0].value == "On show" and c.column > 5)
    c.value = c.value.replace("$", "")


def loose_level(b):
    """The heading of a table that no longer holds on to the figure it starts from."""
    c = next(c for row in b["LBO"].iter_rows() for c in row[2:] if c.data_type == "f" and str(c.value).startswith("=Value!$"))
    c.value = c.value.replace("$", "")


def stray_company(b):
    """A company whose multiple is worked out otherwise than those above and below."""
    sheet = b["Peers"]
    row = next(r for r in sheet.iter_rows() if any(c.data_type == "f" and "IF(" in c.value for c in r[2:]) and r[0].row > 8)
    c = next(c for c in row[2:] if c.data_type == "f" and "IF(" in c.value)
    c.value += "+0"


BUILT = {
    "row": [unanchored, typed_over, broken_off, stray_company, case_chosen_apart, loose_level],
    "loop": [circular],
    "typed over": [frozen, frozen_row, case_typed_over],
    "constant": [buried, doubled, a_year_of_days],
    "name": [named],
    "length": [long],
    "nested IF": [nested],
    "timeline": [shifted],
    "patchwork": [patched],
    "hidden": [
        lambda b: setattr(b["Workings"], "sheet_state", "hidden"),
        lambda b: setattr(b["Value"].row_dimensions[9], "hidden", True),
        lambda b: setattr(b["Value"].column_dimensions["C"], "hidden", True),
    ],
    "iteration": [lambda b: setattr(b.calculation, "iterate", True)],
}


def built(job):
    path, rule, n = job
    book = openpyxl.load_workbook(path)
    if rule:
        BUILT[rule][n](book)
    with tempfile.TemporaryDirectory() as d:
        copy = Path(d, path.name)
        book.save(copy)
        found = {b[0] for b in structure.audit(copy)[2]}
    name = "untouched" if not rule else getattr(BUILT[rule][n], "__name__", "").replace("<lambda>", "hidden or repeated").replace("_", " ")
    return f"built: {rule or 'sound'} ({name})", rule in found if rule else not found, ", ".join(sorted(found))


# --- What a workbook says ------------------------------------------------------------

def part_of(z, tab):
    """The file inside the workbook that holds a tab."""
    n = re.findall(r'<sheet name="(\w+)"', z.read("xl/workbook.xml").decode()).index(tab) + 1
    return f"xl/worksheets/sheet{n}.xml"


def value(x):
    return lambda cell: re.sub(r"<v>[^<]*</v>", f"<v>{x}</v>", cell)


def formula(old, new):
    return lambda cell: re.sub(r"(<f[^>]*>[^<]*)" + re.escape(old), lambda m: m[1] + new, cell, count=1)


def row_below(cell):
    """The formula of a cell, read one row further down. What it shows stays."""
    return re.sub(r"<f>[^<]*", lambda m: re.sub(r"([A-Z]+)(\d+)(?=[:,)]|$)", lambda c: f"{c[1]}{int(c[2]) + 1}", m[0]), cell)


def other_lever(cell):
    """A table that varies the two figures the wrong way round."""
    return re.sub(r'r1="(\w+)" r2="(\w+)"', r'r1="\2" r2="\1"', cell)


def nudged(cell):
    return re.sub(r"<v>([^<]*)</v>", lambda m: f"<v>{float(m[1]) * (1 + 1e-7)!r}</v>", cell)


TRIAL = "Tried by Excel while it fills the comparison. Leave at zero"
SAID = {
    "a value out by one part in ten million": ("Forecast", "Operating income", "FY28E", nudged),
    "a plus for a minus in one pass": ("Interest", "Net income incl. minorities", "FY28E", lambda c: c.replace("-", "+", 1)),
    "a formula turned into the number it showed": ("Forecast", "Revenue", "FY28E", lambda c: re.sub(r"<f>.*?</f>", "", c)),
    "a cell that depends on itself": ("Interest", "Net income", "FY28E", lambda c: re.sub(r"<f>[^<]*", lambda m: m[0] + "+0*" + re.search(r'r="(\w+)"', c)[1], c)),
    "a check that passes and should not": ("Summary", "The value per share is a number", None, value("LOOK")),
    "a verdict that is not the sum of the checks": ("Summary", "Together, as every tab shows it", None, value("look at the Summary")),
    "a question that is not counted": ("Summary", "Questions, as every tab counts them", None, value(3)),
    "a year that is not the first": ("Summary", "The buyout keeps to its leverage covenant", 3, value("FY28E")),
    "a heading that says otherwise than the Summary": ("Credit", None, None, value("Base case. Checks: look at the Summary")),
    "a heading that names another case": ("Forecast", None, None, value("Upside case. Checks: all pass")),
    "a case that is not the one chosen": ("Cases", "Its name", None, value("Upside")),
    "a case that reads the figures of another line": ("Cases", "Growth, every year", None, row_below),
    "an assumption taken from the wrong line of the cases": ("Value", "Growth, every year", None, row_below),
    "a switch that turns nothing": ("Cases", "Case in use", None, formula("B5", "C10")),
    "a list without the last case": ("Summary", "list", None, lambda s: s.replace(",4", "")),
    "a trial that was left on": ("Cases", TRIAL, None, value(2)),
    "a case on the Summary with the value of another": ("Summary", "Value per share in each case", 3, value(99)),
    "a bar that starts at the price instead of the low end": ("Summary", "Discounted cash flow", 13, nudged),
    "a method with the ends of another": ("Summary", "Buyout, highest price", None, row_below),
    "a sum on the Summary that is another line": ("Summary", "Total sources", None, row_below),
    "a comparison of another figure": ("Cases", "Value per share", None, formula("Value!B", "Value!C")),
    "a table that varies the wrong figures": ("LBO", "corner", None, other_lever),
    "a step in the middle of a table that is not nothing": ("LBO", "middle", None, value(0.5)),
    "a DCF table that was not worked out again": ("Value", "table", None, nudged),
    "a buyout table that was not worked out again": ("LBO", "table", None, nudged),
    "a merger table that was not worked out again": ("Merger", "table", None, nudged),
    "last year's months added instead of taken away": ("Peers", ("Twelve months: sales, EBITDA", 4), None, formula("-", "+")),
    "a market value on the shares before awards and options": ("Peers", ("Peers", 1), None, formula("*G", "*C")),
    "an enterprise value that adds the cash": ("Peers", ("Peers", 2), None, formula("-L", "+L")),
    "a beta freed of the wrong debt": ("Capital", ("Risk", 3), None, row_below),
    "depreciation added to EBITDA": ("Value", "Less depreciation & amortization", "FY28E", formula("-", "0+")),
    "a discount factor out by one part in ten million": ("Value", "Worth today of one dollar", "FY28E", nudged),
    "a yearly return that leaves out the purchase": ("LBO", "Yearly return if sold", "FY30E", lambda c: re.sub(r"IRR\((\w)(\d+)", lambda m: f"IRR({m[1]}{int(m[2]) + 1}", c)),
    "a merger whose sources are not its uses": ("Merger", "Total sources", None, nudged),
    "a comparison that was not worked out again": ("Cases", "table", None, nudged),
}


def said(job):
    path, fault = job
    with tempfile.TemporaryDirectory() as d:
        copy = Path(d, path.name)
        for beside in (path.with_suffix(".json"), Path(path.parent, path.name.split(".")[0] + ".json")):
            shutil.copy(beside, d)
        if not fault:
            shutil.copy(path, copy)
        else:
            tab, label, year, change = SAID[fault]
            book = openpyxl.load_workbook(path)
            if label == "list":
                at = ""
            elif label in ("table", "corner", "middle"):
                ref = next(c.value.ref for row in book[tab].iter_rows() for c in row if isinstance(c.value, verify.DataTableFormula))
                # Its last cell with a number: some have no answer to give.
                shown = openpyxl.load_workbook(path, data_only=True)[tab][ref] if label == "table" else []
                last = next((c.coordinate for row in reversed(shown) for c in reversed(row) if isinstance(c.value, (int, float))), None)
                left, top, right, _ = verify.range_boundaries(ref)
                at = {"table": last, "corner": ref.split(":")[0], "middle": book[tab].cell(top - 1, (left + right) // 2).coordinate}[label]
            else:
                at = "A3" if label is None else first_peer(book, tab, *label).coordinate if isinstance(label, tuple) else (single(book, tab, label).offset(column=year) if isinstance(year, int) else spot(book, tab, label, year) if year else single(book, tab, label)).coordinate
            with zipfile.ZipFile(path) as old, zipfile.ZipFile(copy, "w", zipfile.ZIP_DEFLATED) as new:
                inside = part_of(old, tab)
                for n in old.namelist():
                    text = old.read(n)
                    if n == inside:
                        before = text.decode()
                        after = change(before) if label == "list" else re.sub(rf'<c r="{at}"[^>]*>.*?</c>', lambda m: change(m[0]), before, count=1)
                        if after == before:
                            raise SystemExit(f"{fault}: nothing was planted in {tab}!{at}")
                        text = after.encode()
                    new.writestr(n, text)
        try:
            _, _, _, a, b, c, apart, *_ = verify.check(copy)
            worst = max(a, b, c)
            seen = worst[1] if worst[0] > verify.LIMIT or apart >= 5 else ""
        except SystemExit as e:
            seen = str(e)
    return f"said: {fault or 'untouched'}", bool(seen) if fault else not seen, seen


if __name__ == "__main__":
    path = Path(sys.argv[1], f"{sys.argv[2] if len(sys.argv) > 2 else 'KO'}.base.xlsx")
    faults = [(path, None, 0)] + [(path, rule, n) for rule, plants in BUILT.items() for n in range(len(plants))]
    bad = 0
    with ProcessPoolExecutor(8) as pool:
        jobs = [pool.submit(built, f) for f in faults] + [pool.submit(said, (path, f)) for f in [None, *SAID]]
        for job in jobs:
            name, ok, seen = job.result()
            bad += not ok
            print(f"{'as it should' if ok else 'MISSED':14}{name:62}{seen[:90]}")
    print(f"{len(jobs) - bad} of {len(jobs)} came out as they should")
    sys.exit(bad > 0)
