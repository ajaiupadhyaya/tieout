"""Checks the engine against two independent calculations.

1. Every formula in each exported workbook is recalculated here, from the inputs
   up, by a small evaluator that shares no code with the engine.
2. The forecast and valuation are rebuilt by hand below, straight from the inputs
   and the filed figures, without looking at any formula.

Run:  cargo run --release -p tieout-models --example export_all -- OUT
      uv run --with openpyxl python checks/verify.py OUT
"""

import math
import re
import sys
from concurrent.futures import ProcessPoolExecutor
from datetime import date
from pathlib import Path

import openpyxl

NAN = float("nan")
LIMIT = 1e-9


def read(path):
    formulas = openpyxl.load_workbook(path)
    values = openpyxl.load_workbook(path, data_only=True)
    about = {r[0].value: r[1].value for r in formulas["About"].iter_rows() if r[0].value != "Note"}
    rows = {}
    for f, v in zip(formulas["Model"].iter_rows(min_row=2), values["Model"].iter_rows(min_row=2)):
        got = v[3].value
        got = float(got) if isinstance(got, (int, float)) else NAN
        rows[f[3].row] = dict(money=f[3].number_format.startswith("#,##0;"), kind=f[2].value, formula=f[3].value, engine=got, key=f[4].value)
    return about, rows


# --- 1. Recalculate the workbook ---------------------------------------------------

def when(a, b, yes, no):
    if math.isnan(a) or math.isnan(b):
        return NAN
    return yes() if a > b else no()


def power(a, b):
    try:
        r = a ** b
        return r if isinstance(r, float) else NAN
    except (ZeroDivisionError, OverflowError):
        return NAN


class Num(float):
    """A float whose division by zero is an error value, as in a spreadsheet."""

    def __add__(s, o): return Num(float(s) + float(o))
    __radd__ = __add__
    def __sub__(s, o): return Num(float(s) - float(o))
    def __mul__(s, o): return Num(float(s) * float(o))
    def __truediv__(s, o): return Num(float(s) / float(o)) if float(o) != 0 else Num(NAN)
    def __pow__(s, o): return Num(power(float(s), float(o)))
    def __neg__(s): return Num(-float(s))


def pick(f):
    def run(*v):
        return Num(NAN) if any(math.isnan(x) for x in v) else Num(f(v))
    return run


def split(text):
    """Splits the arguments of a function call at its own commas."""
    out, depth, start = [], 0, 0
    for i, c in enumerate(text):
        depth += (c == "(") - (c == ")")
        if c == "," and depth == 0:
            out.append(text[start:i])
            start = i + 1
    return out + [text[start:]]


def translate(f):
    """Spreadsheet formula to Python source."""
    i = f.find("IF(")
    if i < 0:
        f = re.sub(r"\bD(\d+)\b", r"v[\1]", f).replace("^", "**").replace("NA()", "Num(NAN)")
        return re.sub(r"(?<![\w\[.])(\d+(?:\.\d+)?(?:e-?\d+)?)(?![\w\]])", r"Num(\1)", f)
    depth, j = 1, i + 3
    while depth:
        depth += (f[j] == "(") - (f[j] == ")")
        j += 1
    test, yes, no = split(f[i + 3 : j - 1])
    depth = 0
    for k, c in enumerate(test):
        depth += (c == "(") - (c == ")")
        if c == ">" and depth == 0:
            a, b = test[:k], test[k + 1 :]
    inner = f"when({translate(a)},{translate(b)},lambda:{translate(yes)},lambda:{translate(no)})"
    return translate(f[:i]) + inner + translate(f[j:]) if f[:i] or f[j:] else inner


def recalculate(rows):
    scope = dict(when=when, Num=Num, NAN=NAN, EXP=lambda x: Num(math.exp(x)), MIN=pick(min), MAX=pick(max))
    v, code = {}, {}
    for r, c in rows.items():
        if isinstance(c["formula"], str) and c["formula"].startswith("="):
            v[r] = Num(0)
            code[r] = compile(translate(c["formula"][1:]), c["key"], "eval")
        else:
            v[r] = Num(c["formula"])
    scope["v"] = v
    # Plain repeated sweeps in sheet order, as a spreadsheet with iteration on would do.
    for sweep in range(2000):
        moved = False
        for r, c in code.items():
            new = Num(eval(c, scope))
            old = v[r]
            if not (new == old or (math.isnan(new) and math.isnan(old))):
                moved = moved or math.isnan(new) != math.isnan(old) or abs(new - old) > 1e-13 * max(abs(new), 1e-6)
                v[r] = new
        if not moved:
            return v, sweep
        # An error met before its inputs were ready must not stay in a loop.
        if sweep < 5:
            for r in code:
                if math.isnan(v[r]):
                    v[r] = Num(0)
    raise SystemExit("no fixed point")


# --- 2. Rebuild the valuation by hand -----------------------------------------------

def by_hand(about, rows):
    given = {c["key"]: c["engine"] for c in rows.values() if c["kind"] in ("input", "filed")}
    known = {c["key"]: c["engine"] for c in rows.values()}
    fy, bs = about["Last annual report"], about["Starting balance sheet"]
    years = about["Forecast years"].split()
    day = lambda k: date.fromisoformat(about[k])
    out = {}

    def start(line, period=fy):
        # Remainders are not filed; they are total less named lines, checked in part 1.
        return known.get(f"{line}.{period}", 0.0)

    def rate(name, y, default=0.0):
        return given.get(f"{name}.{y}", default)

    growth_up, margin_up = given["GrowthShift"], given["MarginShift"]
    g_end = given["TerminalGrowth"]
    y0 = years[0]
    minority = given["MinorityShare"]

    names = ["Receivables", "Inventory", "OtherCurrentAssets", "LeaseAssets", "OtherAssets"]
    owed = ["Payables", "OtherCurrentLiabilities", "LeaseLiabilities", "OtherLiabilities"]
    bal = {k: start(k) for k in names + owed}
    revenue, cash = start("Revenue"), start("Cash")
    idle = start("ShortInvestments")
    debt, ppe = start("ShortDebt") + start("LongDebt"), start("Ppe")
    has_ppe = f"Ppe.{fy}" in known
    soft = start("Intangibles")
    revolver, losses = 0.0, given[f"LossesBroughtForward.{y0}"]
    trading_losses = losses  # before interest: what shelters free cash flow
    wc = sum(bal[k] for k in names) - sum(bal[k] for k in owed)
    flows, tax0, done = [], None, {}

    for i, y in enumerate(years):
        rev = revenue * (1 + rate("GrowthRate", y) + growth_up)
        cogs = rev * rate("CostOfRevenueRate", y)
        opex = rev * (rate("SgaRate", y) + rate("ResearchDevelopmentRate", y) + rate("OtherOperatingRate", y) - margin_up)
        wear = ppe * rate("DepreciationRate", y)
        amort = min(rate("AmortizationYearly", y), max(soft, 0)) if f"AmortizationYearly.{y}" in given else 0.0
        # The cost ratios already hold depreciation at its past share; charge only the rest.
        held = rev * given[f"DepreciationInCosts.{y}"] if f"DepreciationInCosts.{y}" in given else wear + amort
        ebit = rev - cogs - opex - (wear + amort - held)

        base = cogs if f"CostOfRevenue.{fy}" in known else rev
        new = {k: v * rev / revenue for k, v in bal.items()}
        for k, days, on in [("Receivables", "ReceivableDays", rev), ("Inventory", "InventoryDays", base), ("Payables", "PayableDays", base)]:
            if f"{days}.{y}" in given:
                new[k] = on * given[f"{days}.{y}"] / 365
        wc_new = sum(new[k] for k in names) - sum(new[k] for k in owed)

        w = i / len(years)
        capex = (1 - w) * rev * rate("CapexRate", y) + w * (wear + g_end * ppe)
        stock = rev * rate("StockCompRate", y)
        debt_new = debt * rev / revenue
        floor = given["MinimumCash"]
        tax_rate = rate("TaxRate", y)

        # Interest and cash depend on each other: bisect on closing net position instead of iterating.
        def close(cash_end, rev_end):
            earned = rate("CashYield", y) * max((cash + cash_end) / 2 + idle, 0)
            paid = rate("DebtRate", y) * (debt + debt_new + revolver + rev_end) / 2
            pretax = ebit - paid + earned + given[f"OtherNonOperating.{y}"]
            used = min(losses, 0.8 * max(pretax, 0))
            net = pretax - tax_rate * (max(pretax, 0) - used)
            mine = net * (1 - minority)
            before = (cash + net + wear + amort + stock - (wc_new - wc) - capex
                      - rate("PayoutRate", y) * max(mine, 0) - net * minority + debt_new - debt)
            back = min(rate("BuybackRate", y) * max(mine, 0), max(before - floor - revolver, 0))
            position = before - back - revolver
            return dict(position=position, pretax=pretax, net=net, mine=mine, used=used, paid=paid, earned=earned)

        def split_up(p):
            return (p, 0.0) if p >= floor else (floor, floor - p)

        lo, hi = -50 * abs(rev) - 1e12, 50 * abs(rev) + 1e12
        for _ in range(200):
            mid = (lo + hi) / 2
            if close(*split_up(mid))["position"] > mid:
                lo = mid
            else:
                hi = mid
        c = close(*split_up(lo))
        cash_end, rev_end = split_up(c["position"])

        sheltered = min(trading_losses, 0.8 * max(ebit, 0))
        nopat = ebit - tax_rate * (max(ebit, 0) - sheltered)
        trading_losses += max(-ebit, 0) - sheltered
        fcf = nopat + wear + amort - capex - (wc_new - wc)
        flows.append(fcf)
        if i == 0:
            tax0, wc_pace = tax_rate, wc - wc_new
        for k, v in dict(Revenue=rev, OperatingIncome=ebit, NetIncome=c["mine"], Cash=cash_end, Revolver=rev_end,
                         InterestExpense=c["paid"], InterestIncome=c["earned"], FreeCashFlow=fcf).items():
            out[f"{k}.{y}"] = v
        losses = losses - c["used"] + max(-c["pretax"], 0)
        if has_ppe:
            ppe = ppe + capex - wear
        soft -= amort
        dividend0 = -rate("PayoutRate", y) * max(c["mine"], 0) if i == 0 else dividend0
        revenue, cash, revolver, debt, bal, wc = rev, cash_end, rev_end, debt_new, new, wc_new

    # Cost of capital.
    cap = given["Price"] * given["BasicShares"]
    owed_now = given["Debt"] if "Debt" in given else known["Debt"]
    lever = owed_now / cap
    beta = given["UnleveredBeta"] * (1 + (1 - given["MarginalTax"]) * lever)
    beta = given["BetaWeight"] * beta + (1 - given["BetaWeight"]) * given["RegressionBeta"]
    ke = given["RiskFree"] + beta * given["EquityPremium"]
    ebit_ltm = known["OperatingIncome.LTM"]
    interest = known.get("InterestExpense.LTM", known.get(f"InterestExpense.{fy}", owed_now * given["RiskFree"]))
    cover = ebit_ltm / interest if interest > 0 else 100
    steps = [(8.5, .004), (6.5, .0055), (5.5, .007), (4.25, .0078), (3, .0089), (2.5, .0111), (2.25, .0138), (2, .0184),
             (1.75, .0275), (1.5, .0321), (1.25, .0509), (.8, .0885), (.65, .1261), (.2, .16)]
    kd = given["RiskFree"] + next((s for c, s in steps if cover >= c), .19)
    wacc = (cap * ke + owed_now * kd * (1 - given["MarginalTax"])) / (cap + owed_now) + given["WaccShift"]

    # Timing: money arrives evenly through each year.
    gone = (day("Starting balance sheet date") - day("Fiscal year end")).days / 365
    ahead = 1 - gone
    ytd = bs != fy
    if ytd and all(f"{k}.{bs}" in known for k in ("OperatingIncome", "Depreciation", "Capex")):
        e = start("OperatingIncome", bs)
        flows[0] -= e - tax0 * max(e, 0) + start("Depreciation", bs) + start("Capex", bs) + wc_pace * gone
    elif ytd:
        flows[0] *= ahead
    value, clock = 0.0, 0.0
    for i, f in enumerate(flows):
        span = ahead if i == 0 else 1.0
        value += f / (1 + wacc) ** (clock + span / 2)
        clock += span
    profit = ebit - given["TerminalTax"] * max(ebit, 0)
    perpetual = profit * (1 + g_end) * (1 - g_end / given["ReturnOnNew"]) / (wacc - g_end) if wacc > g_end + 1e-6 else NAN
    value += perpetual / (1 + wacc) ** (clock - 0.5)

    # A line the quarterly report leaves out is carried from the annual one.
    def opening(line):
        return known.get(f"{line}.{bs}", start(line) if bs != fy else 0.0)

    # Stakes in affiliates count only where their profit is not already in operating income.
    kinds = ["Cash", "ShortInvestments"] + ["LongInvestments"] * ("BridgeLong" in known)
    spare = sum(opening(k) for k in kinds)
    worth = value + spare - owed_now - given.get("Preferred", 0)
    book = opening("MinorityEquity") + opening("TemporaryEquity")
    worth -= max(book, given["MinorityShare"] * worth)
    wait = max((day("Price date") - day("Starting balance sheet date")).days, 0) / 365
    worth = worth * (1 + ke) ** wait + dividend0 * wait

    # Options by the treasury method: solve the quadratic instead of iterating.
    unvested = given.get(f"UnvestedShares.{fy}", 0)
    counted = "OptionShares" in known
    plain = given["BasicShares"] + (unvested if 0 < unvested < 0.1 * known[f"DilutedShares.{fy}"] else 0)
    share = worth / plain
    if counted:
        n, k = given[f"OptionsOutstanding.{fy}"], given[f"OptionsStrike.{fy}"]
        if share > k:
            share = (worth + n * k) / (plain + n)
    out |= {"Wacc": wacc, "CostOfEquity": ke, "EnterpriseValue": value, "TerminalValue": perpetual, "ValuePerShare": share}
    return out


def gap(a, b, money):
    """Relative gap. Dollar amounts that should cancel to zero are judged against a million."""
    if math.isnan(a) or math.isnan(b):
        return 0.0 if math.isnan(a) and math.isnan(b) else math.inf
    return abs(a - b) / max(abs(a), abs(b), 1e6 if money else 1e-3)


def check(path):
    about, rows = read(path)
    v, sweeps = recalculate(rows)
    first = max((gap(v[r], c["engine"], c["money"]), c["key"]) for r, c in rows.items())
    engine = {c["key"]: c["engine"] for c in rows.values()}
    hand = by_hand(about, rows)
    money = {c["key"]: c["money"] for c in rows.values()}
    second = max((gap(x, engine[k], money[k]), k) for k, x in hand.items())
    return path.name, len(rows), sweeps, first, second, engine["ValuePerShare"], hand["ValuePerShare"]


if __name__ == "__main__":
    files = sorted(Path(sys.argv[1]).glob("*.xlsx"))
    if not files:
        raise SystemExit("no workbooks found")
    bad = 0
    print(f"{'workbook':20}{'cells':>7}{'worst recalculated cell':>34}{'worst cell by hand':>34}{'value':>12}")
    with ProcessPoolExecutor(8) as pool:
        for name, n, _, a, b, x, h in pool.map(check, files):
            ok = a[0] <= LIMIT and b[0] <= LIMIT
            bad += not ok
            print(f"{name:20}{n:7}{a[0]:12.1e} {a[1]:>21}{b[0]:12.1e} {b[1]:>21}{x:12.4f}{'' if ok else f'  MISMATCH ({h:.4f})'}")
    print(f"{len(files) - bad} of {len(files)} workbooks agree to {LIMIT:g}")
    sys.exit(bad > 0)
