"""Recover numeric input edits from a matched original and edited Tieout workbook."""
import argparse
import datetime
import json
import math
import re
from pathlib import Path

import openpyxl
from openpyxl.utils.cell import range_boundaries


def locations(book):
    """Read the export's own key map, including horizontal and vertical case ranges."""
    cases = book["Cases"]
    names = [cell.value for cell in cases[9][2:] if cell.value]
    if not names or names[0] != "Base":
        raise ValueError("Missing case names")
    for row in book["Sources"].iter_rows(min_row=5):
        key, kind, where = row[0].value, row[3].value, row[4].value
        if kind != "assumption":
            continue
        tab, addr = where.split("!")
        home = book[tab][addr]
        scale = 1e6 if home.number_format.startswith("#,##0") else 1
        if home.data_type != "f" or home.value == "=NA()":
            yield ("Base", key), home, scale
            continue
        match = re.fullmatch(r"=Cases!([A-Z]+[0-9]+)", home.value.replace("$", ""))
        if not match:
            raise ValueError(f"Unrecognized assumption formula at {where}")
        live = cases[match[1]].value
        ref = re.fullmatch(r"=INDEX\(([A-Z0-9]+:[A-Z0-9]+),[A-Z0-9]+\)", live.replace("$", ""))
        if not ref:
            raise ValueError(f"Missing case range for {key}")
        a, b, c, d = range_boundaries(ref[1])
        if (c-a+1)*(d-b+1) != len(names):
            raise ValueError(f"Wrong case count for {key}")
        for i, name in enumerate(names):
            yield (name, key), cases.cell(b+i if a == c else b, a if a == c else a+i), scale


def capture(original, changed, ticker, reason, date, prior=None):
    source, edited = (openpyxl.load_workbook(f) for f in (original, changed))
    for tab in ("Summary", "Cases"):
        if source[tab]["A1"].value != edited[tab]["A1"].value:
            raise ValueError("Workbooks are from different issuers")
    if source["Summary"]["A2"].value != edited["Summary"]["A2"].value:
        raise ValueError("Workbooks have different valuation dates")
    spec = json.loads(Path(prior).read_text()) if prior else dict(version=1,ticker=ticker,edits=[])
    if spec["ticker"] != ticker or spec["version"] != 1:
        raise ValueError("Incorrect prior file")
    edits = {(e["case"],e["key"]): e for e in spec["edits"]}
    new = {(case,key):(cell,scale) for (case,key),cell,scale in locations(edited)}
    for pair, cell, scale in locations(source):
        other, units = new.pop(pair)
        if units != scale or (cell.parent.title,cell.coordinate) != (other.parent.title,other.coordinate):
            raise ValueError(f"Moved or reformatted input {pair}")
        if cell.value == other.value:
            continue
        if type(other.value) not in (float,int) or not math.isfinite(other.value):
            raise ValueError(f"Expected a finite number for {pair}")
        if isinstance(cell.value,(int,float)) and math.isclose(cell.value,other.value,rel_tol=1e-13):
            continue
        old = None if cell.value in (None,"=NA()") else cell.value*scale
        edits[pair] = dict(case=pair[0],key=pair[1],prior=edits.get(pair,{}).get("prior",old),
                           value=other.value*scale,reason=reason,date=date)
    if new:
        raise ValueError("Unexpected inputs in edited workbook")
    spec["edits"] = list(edits.values())
    choice = edited["Cases"]["B5"].value
    if type(choice) is not int or choice < 1 or not edited["Cases"].cell(9,choice+2).value:
        raise ValueError("Invalid case selector")
    spec["active"] = edited["Cases"].cell(9,choice+2).value
    return spec


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("original")
    p.add_argument("changed")
    p.add_argument("--ticker",required=True)
    p.add_argument("--reason",required=True)
    p.add_argument("--date",default=datetime.date.today().isoformat())
    p.add_argument("--prior",help="Overlay used for the original export")
    print(json.dumps(capture(**vars(p.parse_args())),indent=2,allow_nan=False))
