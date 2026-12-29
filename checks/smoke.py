"""CLI, XLSX, spreadsheet edit and refreshed case parity without market or cache dependencies."""
import csv
import json
from pathlib import Path
import subprocess
import sys
import tempfile

import openpyxl

from capture import capture, locations
import verify


def test(binary, root):
    def run(*args):
        return subprocess.check_output([binary,*args,"--snapshot"],text=True)
    prior = Path("docs/example/KO.json")
    original, changed, updated = (root / f"{k}.xlsx" for k in ("original","changed","updated"))
    run("export","KO",original,"--overrides",prior)
    rows, rest, tables, values, loose = verify.read(original)
    verify.tabs(verify.Sheet(rows | rest),rest,tables,values,loose)
    book = openpyxl.load_workbook(original)
    addresses = {p:c for p,c,_ in locations(book)}
    addresses["Analyst","PriceMix.FY26E"].value = .045
    addresses["Base","MinimumCash"].value = 1500
    book["Cases"]["B5"] = 5
    # A throwaway input copy. Openpyxl cannot preserve native data tables for production.
    book.save(changed)
    spec = capture(original,changed,"KO","Revised price and liquidity","2026-12-24",prior)
    overlay = root/"changes.json"
    overlay.write_text(json.dumps(spec))
    run("export","KO",updated,"--overrides",overlay)
    rows, rest, tables, values, loose = verify.read(updated)
    verify.tabs(verify.Sheet(rows | rest),rest,tables,values,loose)
    data = json.loads(run("scenarios","KO","--json","--overrides",overlay))
    active, = [c for c in data if c["active"]]
    assert active["case"] == "Analyst"
    assert active["outputs"]["PriceMix.FY26E"] == .045
    assert active["outputs"]["MinimumCash"] == 1.5e9
    assert abs(active["value"]-values["Summary"]["B4"].value)<1e-8
    csv_rows = list(csv.DictReader(run("scenarios","KO","--overrides",overlay).splitlines()))
    assert len(csv_rows) == len(data)
    for i,case in enumerate(csv_rows):
        assert abs(float(case["Value"])-data[i]["value"])<1e-8
        assert abs(values["Cases"].cell(11,3+i).value-data[i]["value"])<1e-8
    assert csv_rows[3]["FirstLeverageBreach"] == "FY27E"
    print("KO scenario refresh and CSV parity passed")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as folder:
        test(sys.argv[1],Path(folder))
