"""Checks the engine against two independent calculations.

1. Every formula on every tab of each exported workbook is recalculated here, from the
   inputs up, by a small evaluator that shares no code with the engine. So is every cell
   of the sensitivity tables, by running the whole workbook again.
2. The forecast, valuation, peers, buyout, merger and credit view, or for a bank its
   forecast and equity value, are rebuilt by hand below, straight from the inputs and
   the filed figures, without looking at any formula.
3. The options are priced on a lattice written here, five trials of the simulation are
   repeated through part 2, and a few hundred more are drawn with Python's own random
   numbers. Their mean, and the spread and correlation of 4,000 draws, have to agree with
   the engine's within sampling error.

Run:  cargo run --release -p tieout-models --example export_all -- OUT
      uv run --with openpyxl python checks/verify.py OUT
"""

import json
import math
import random
import re
import statistics
import sys
from concurrent.futures import ProcessPoolExecutor
from datetime import date
from pathlib import Path

import openpyxl
from openpyxl.utils import coordinate_to_tuple, range_boundaries
from openpyxl.worksheet.formula import DataTableFormula

NAN = float("nan")
LIMIT = 1e-9


def read(path):
    """Every cell of every tab, by tab and address, and the model's own cells by key."""
    formulas = openpyxl.load_workbook(path)
    values = openpyxl.load_workbook(path, data_only=True)
    named = {}
    for r in formulas["Sources"].iter_rows(min_row=5):
        key, kind, where = r[0].value, r[3].value, r[4].value
        tab, at = where.split("!")
        named[(tab, *coordinate_to_tuple(at))] = (key, kind)
    model, rest, tables, loose = {}, {}, [], {}
    for tab in formulas:
        if tab.title == "Sources":
            continue
        for row, kept in zip(tab.iter_rows(), values[tab.title].iter_rows()):
            for f, v in zip(row, kept):
                at = (tab.title, f.row, f.column)
                if isinstance(f.value, DataTableFormula):
                    tables.append((tab.title, f.value))
                elif at in named or isinstance(f.value, str) and f.value.startswith("=") and f.data_type == "f":
                    got = float(v.value) if isinstance(v.value, (int, float)) else NAN
                    key, kind = named.get(at, (f"{tab.title}!{f.coordinate}", "link"))
                    cell = dict(money=f.number_format.startswith("#,##0"), kind=kind, formula=f.value, engine=got, key=key, tab=tab.title)
                    (model if at in named else rest)[at] = cell
                elif tab.title in ("Summary", "Value") and isinstance(f.value, (int, float)):
                    loose[at] = float(f.value)  # the circuit breaker, and what the tables vary
    if len(model) != len(named):
        raise SystemExit(f"{path.name}: a cell the Sources tab lists is empty")
    # In the order of the model, which is the order of the Sources tab.
    return {at: model[at] for at in named}, rest, tables, values, loose


# --- 1. Recalculate the workbook ---------------------------------------------------

TOKEN = re.compile(r"\s*(?:(\d+(?:\.\d*)?(?:[eE][+-]?\d+)?)|(?:_xlfn\.)?([A-Z]+)\(|((?:[A-Za-z]+!)?[A-Z]{1,3}\d+)|(.))")


class Formula:
    """Turns one spreadsheet formula into a tree of functions of the sheet.

    It knows the few things Tieout writes and refuses anything else, so text in a
    workbook is never run as code.
    """

    def __init__(self, text, tab):
        self.text, self.at, self.tab, self.cells = text, 0, tab, set()
        self.step()
        self.run = self.compare()
        if self.kind != "end":
            raise ValueError(f"cannot read {text!r}")

    def step(self):
        if self.at >= len(self.text):
            self.kind, self.value = "end", None
            return
        m = TOKEN.match(self.text, self.at)
        self.at = m.end()
        number, name, cell, sign = m.groups()
        if number:
            self.kind, self.value = "number", float(number)
        elif name:
            self.kind, self.value = "call", name
        elif cell:
            tab, _, at = cell.rpartition("!")
            self.kind, self.value = "cell", (tab or self.tab, *coordinate_to_tuple(at))
        else:
            self.kind, self.value = "sign", sign

    def take(self, sign):
        if (self.kind, self.value) != ("sign", sign):
            raise ValueError(f"expected {sign!r} in {self.text!r}")
        self.step()

    def next_is(self, signs):
        return self.kind == "sign" and self.value in signs

    def compare(self):
        a = self.sums()
        if self.next_is(">"):
            self.step()
            b = self.sums()
            return lambda v: greater(a(v), b(v))
        return a

    def left(self, signs, part):
        a = part()
        while self.next_is(signs):
            op = OPS[self.value]
            self.step()
            a = (lambda a, b, op: lambda v: op(a(v), b(v)))(a, part(), op)
        return a

    def sums(self):
        return self.left("+-", self.products)

    def products(self):
        return self.left("*/", self.powers)

    def powers(self):
        return self.left("^", self.atom)

    def atom(self):
        kind, value = self.kind, self.value
        self.step()
        if kind == "number":
            return lambda v: value
        if kind == "cell":
            self.cells.add(value)
            return lambda v: v[value]
        if kind == "sign" and value == "-":
            a = self.atom()
            return lambda v: -a(v)
        if kind == "sign" and value == "(":
            a = self.compare()
            self.take(")")
            return a
        if kind == "call" and value == "AGGREGATE":
            return self.aggregate()
        if kind == "call" and value == "SUM":
            cells = self.span(self.take_cell())
            self.take(")")
            return lambda v: sum(v[c] for c in cells)
        if kind == "call" and value in CALLS:
            args = []
            while not self.next_is(")"):
                if args:
                    self.take(",")
                args.append(self.compare())
            self.take(")")
            return CALLS[value](*args)
        raise ValueError(f"cannot read {self.text!r}")

    def take_cell(self):
        if self.kind != "cell":
            raise ValueError(f"expected a cell in {self.text!r}")
        cell = self.value
        self.step()
        return cell

    def span(self, first):
        """The cells from `first` to the one after the colon, in one row or column."""
        self.take(":")
        _, row, col = self.take_cell()
        tab, top, left = first
        cells = [(tab, r, c) for r in range(top, row + 1) for c in range(left, col + 1)]
        self.cells.update(cells)
        return cells

    def aggregate(self):
        """AGGREGATE(16,6,a:b,q): the percentile of the cells that are not errors."""
        for want in (16, 6):
            if (self.kind, self.value) != ("number", want):
                raise ValueError(f"cannot read {self.text!r}")
            self.step()
            self.take(",")
        cells = self.span(self.take_cell())
        self.take(",")
        q = self.value
        self.step()
        self.take(")")
        return lambda v: percentile([v[c] for c in cells], q)


def percentile(values, q):
    good = sorted(x for x in values if not math.isnan(x))
    if not good:
        return NAN
    at = q * (len(good) - 1)
    low = math.floor(at)
    return good[low] + (at - low) * (good[min(low + 1, len(good) - 1)] - good[low])


def greater(a, b):
    return NAN if math.isnan(a) or math.isnan(b) else float(a > b)


def power(a, b):
    try:
        r = a ** b
        return r if isinstance(r, float) else NAN
    except (ZeroDivisionError, OverflowError):
        return NAN


def pick(f):
    def call(a, b):
        def run(v):
            x, y = a(v), b(v)
            return NAN if math.isnan(x) or math.isnan(y) else f(x, y)
        return run
    return call


def choose(test, yes, no):
    def run(v):
        t = test(v)
        return NAN if math.isnan(t) else yes(v) if t else no(v)
    return run


def otherwise(a, b):
    def run(v):
        x = a(v)
        return b(v) if math.isnan(x) else x
    return run


OPS = {"+": lambda a, b: a + b, "-": lambda a, b: a - b, "*": lambda a, b: a * b, "/": lambda a, b: a / b if b != 0 else NAN, "^": power}
CALLS = {"IF": choose, "IFERROR": otherwise, "MIN": pick(min), "MAX": pick(max), "EXP": lambda a: lambda v: math.exp(a(v)), "NA": lambda: lambda v: NAN,
         "ISNUMBER": lambda a: lambda v: float(not math.isnan(a(v)))}


def compiled(cell):
    if "code" not in cell:
        cell["code"] = Formula(cell["formula"][1:], cell["tab"])
    return cell["code"]


def recalculate(rows, loose):
    v, code = dict(loose), {}
    for r, c in rows.items():
        if isinstance(c["formula"], str) and c["formula"].startswith("="):
            v[r], code[r] = 0.0, compiled(c).run
        else:
            v[r] = float(c["formula"])
    return settle(rows, v, code)


def settle(rows, v, code):
    """Plain repeated sweeps in the model's order, as a spreadsheet with iteration on would do."""
    for sweep in range(2000):
        moved = False
        for r, f in code.items():
            new, old = f(v), v[r]
            if not (new == old or (math.isnan(new) and math.isnan(old))):
                # Differences of large sums of money never settle below a fraction of a cent.
                least = 1e-4 if rows[r]["money"] else 1e-19
                moved = moved or math.isnan(new) != math.isnan(old) or abs(new - old) > max(1e-13 * abs(new), least)
                v[r] = new
        if not moved:
            return v, sweep
        # An error met before its inputs were ready must not stay in a loop.
        if sweep < 5:
            for r in code:
                if math.isnan(v[r]):
                    v[r] = 0.0
    raise SystemExit("no fixed point")


def rerun(rows, users, v, change, answer):
    """One cell of the solved model `v` after some assumptions change: only what follows from them moves."""
    after, todo = set(), list(change)
    while todo:
        for r in users.get(todo.pop(), ()):
            if r not in after:
                after.add(r)
                todo.append(r)
    before, todo = {answer}, [answer]
    while todo:
        c = rows.get(todo.pop(), {})
        for r in c["code"].cells if "code" in c else ():
            if r not in before:
                before.add(r)
                todo.append(r)
    v = {**v, **change}
    return settle(rows, v, {r: c["code"].run for r, c in rows.items() if r in after and r in before})[0][answer]


# --- 2. Rebuild the valuation by hand -----------------------------------------------

def by_hand(about, given, known, others):
    """Every figure rebuilt from the assumptions. Without `others`, only the value a share."""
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
    flows, tax0, plan = [], None, []

    for i, y in enumerate(years):
        rev = revenue * (1 + rate("GrowthRate", y) + growth_up + given[f"GrowthShock.{y}"])
        cogs = rev * rate("CostOfRevenueRate", y)
        opex = rev * (rate("SgaRate", y) + rate("ResearchDevelopmentRate", y) + rate("OtherOperatingRate", y) - margin_up - given[f"MarginShock.{y}"])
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
        plan.append(dict(revenue=rev, ebitda=ebit + wear + amort, wear=wear + amort, capex=-capex, working=wc - wc_new,
                         other=given[f"OtherNonOperating.{y}"], outside=c["net"] * minority, tax=tax_rate, earns=rate("CashYield", y),
                         mine=c["mine"], ebit=ebit, cash=cash_end, debt=debt_new, revolver=rev_end, wc=wc_new, paid=c["paid"], stock=stock,
                         rate=rate("DebtRate", y), dividends=-rate("PayoutRate", y) * max(c["mine"], 0)))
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
    cover = ebit_ltm / interest if interest > 0 else 100 if ebit_ltm > 0 else -1e9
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

    share, plain, counted = a_share(worth, given, known, fy)
    if others is None:
        return dict(ValuePerShare=share)
    out |= {"Wacc": wacc, "CostOfEquity": ke, "EnterpriseValue": value, "TerminalValue": perpetual, "ValuePerShare": share}

    # --- Deals ---
    ends = [day("Fiscal year end")]
    ends += [ends[0].replace(year=ends[0].year + n) for n in range(1, len(years) + 3)]
    k = min((0, 1), key=lambda n: abs((day("Price date") - ends[n]).days))
    options = (given[f"OptionsOutstanding.{fy}"], given[f"OptionsStrike.{fy}"]) if counted else None
    book_now = opening("MinorityEquity") + opening("TemporaryEquity")
    me = dict(k=k, ends=ends, years=years, cap=cap, plain=plain, options=options, plan=plan, start=start, kd=kd, g=g_end, floor=floor, held=spare)
    out |= peers_by_hand(me, given, known, fy, others["peers"])
    borrowings = [f"{k}.{bs}" in known or f"{k}.{fy}" in known for k in ("ShortDebt", "LongDebt")]
    leases = owed_now - opening("ShortDebt") - opening("LongDebt") if any(borrowings) else 0.0
    out |= buyout_by_hand(me, given, known, fy, leases, max(cap * minority / (1 - minority), book_now))
    out |= merger_by_hand(me, given, others["target"])
    # Profit filed for six months or more of the first forecast year, whatever its balance sheet lacks.
    late = any(f"Revenue.{n}M {y0[:-1]}" in known for n in (6, 9))
    out |= credit_by_hand(me, given, known, fy, bs, owed_now, interest, steps, late, next((f"{n}M {y0[:-1]}" for n in (9, 6, 3) if f"Revenue.{n}M {y0[:-1]}" in known), None), start("Cash") + start("ShortInvestments"))
    return out


def a_share(worth, given, known, fy):
    """Options by the treasury method: solve the quadratic instead of iterating."""
    unvested = given.get(f"UnvestedShares.{fy}", 0)
    counted = "OptionShares" in known
    plain = given["BasicShares"] + (unvested if 0 < unvested < 0.1 * known[f"DilutedShares.{fy}"] else 0)
    share = worth / plain
    if counted:
        n, k = given[f"OptionsOutstanding.{fy}"], given[f"OptionsStrike.{fy}"]
        if share > k:
            share = (worth + n * k) / (plain + n)
    return share, plain, counted


def credit_by_hand(me, given, known, fy, bs, owed, interest, steps, late, quarter, cash):
    out, plan, years = {}, me["plan"], me["years"]
    ratio = lambda earned, due: min(earned / due, 100) if due > 0 else 100 if earned > 0 else NAN
    for y, p in zip(years, plan):
        if f"Borrowings.{y}" not in known:
            continue  # it reports no borrowings at all
        debt = p["debt"] + p["revolver"]
        out[f"DebtToEbitda.{y}"] = debt / p["ebitda"] if p["ebitda"] > 0 else NAN
        out[f"EbitdaCoverage.{y}"] = ratio(p["ebitda"], p["paid"])

    ltm = known["OperatingIncome.LTM"] + known["Depreciation.LTM"]
    if "AltmanZ" in known:
        a, l = known[f"TotalAssets.{bs}"], known[f"TotalLiabilities.{bs}"]
        wc = (known[f"CurrentAssets.{bs}"] - known[f"CurrentLiabilities.{bs}"]) / a
        kept, profit = known[f"RetainedEarnings.{bs}"] / a, known["OperatingIncome.LTM"] / a
        out["AltmanZ"] = 1.2 * wc + 1.4 * kept + 3.3 * profit + 0.6 * me["cap"] / l + known["Revenue.LTM"] / a
        out["AltmanZ2"] = 6.56 * wc + 3.26 * kept + 6.72 * profit + 1.05 * known[f"ParentEquity.{bs}"] / l

    dear = given["RiskFree"] + given["CapacitySpread"]
    most = max(min(ltm * given["TargetLeverage"], known["OperatingIncome.LTM"] / given["TargetCoverage"] / dear), 0)
    out |= {"DebtCapacity": most, "DebtRoom": most - owed}

    # A bad few years. What is owed at the start stays; more is borrowed only when cash runs low.
    # They follow a year mostly over, from its latest balance sheet. In a year just begun they start
    # at the last year end, and the buybacks and loans of its first months are added.
    lines = ("ShortDebt", "LongDebt")
    latest = lambda k: known.get(f"{k}.{quarter}", known.get(f"{k}.{fy}"))
    total = lambda ks, of: sum(x for x in map(of, ks) if x is not None)
    base = total(lines, latest) if any(latest(k) is not None for k in lines) else given["Debt"]
    skip, done, first_cash, wc = 0, 0.0, cash, known[f"NetOperating.{fy}"]
    if late:
        skip, first_cash, wc = 1, total(("Cash", "ShortInvestments"), latest), plan[0]["wc"]
    elif quarter:
        before = [known[f"{k}.{fy}"] for k in lines if f"{k}.{fy}" in known]
        done = known.get(f"Buybacks.{quarter}", 0) + (base - sum(before) if before else 0)
    cash, extra = first_cash, 0.0
    borrowed, covers, turns = [], [], []
    for i, (y, p) in enumerate(list(zip(years, plan))[skip:]):
        hit = max(1 - i / given["DownsideYears"], 0)
        size = 1 - given["DownsideRevenue"] * hit
        sales = p["revenue"] * size
        ebitda = sales * (p["ebitda"] / p["revenue"] - given["DownsideMargin"] * hit)
        due, earns = p["rate"] * (base + extra), p["earns"] * max(cash, 0)
        profit = ebitda - p["wear"]
        flow = ebitda + p["stock"] * size - p["tax"] * max(profit - due + earns, 0) - due + earns
        flow += p["capex"] * (1 - given["DownsideCapex"] * hit) + (wc - p["wc"] * size) + p["dividends"] + (done if i == 0 else 0)
        rest = cash + flow - extra
        least = min(me["floor"], first_cash)
        extra = max(least - rest, 0)
        cash, wc = rest + extra, p["wc"] * size
        borrowed.append(extra)
        covers.append(ratio(profit, due))
        turns.append((base + extra) / ebitda if ebitda > 0 else NAN)
        out |= {f"StressFlow.{y}": flow, f"StressCash.{y}": cash, f"StressBorrowing.{y}": extra, f"StressCoverage.{y}": covers[-1]}
    out |= {"CashNeed": max(borrowed), "WorstCoverage": NAN if any(map(math.isnan, covers)) else min(covers), "PeakLeverage": NAN if any(map(math.isnan, turns)) else max(turns)}
    worst = out["WorstCoverage"]
    out["WorstSpread"] = NAN if math.isnan(worst) else next((s for c, s in steps if worst >= c), .19)

    # Failure: pay each class in turn from what is left.
    left = given["DistressMultiple"] * (interest - 0.75 * plan[0]["capex"])
    left -= given["AdminShare"] * left
    first = min(given["SecuredDebt"], owed)
    second = owed - first + known.get(f"Payables.{bs}", 0) + known.get(f"LeaseLiabilities.{bs}", 0)
    paid = []
    for claim in (first, second):
        paid.append(min(left, claim) / claim if claim > 0 else NAN)
        left -= min(left, claim)
    out |= {"SecuredRecovery": paid[0], "UnsecuredRecovery": paid[1], "LeftForOwners": left}
    out["DefaultRate"] = (me["kd"] - given["RiskFree"]) / (1 - given["UsualRecovery"])
    return out


def bank_by_hand(about, given, known, others):
    """A bank's equity as the cash it can hand to shareholders, without any excess return."""
    fy, bs = about["Last annual report"], about["Starting balance sheet"]
    years = about["Forecast years"].split()
    day = lambda k: date.fromisoformat(about[k])
    gone = (day("Starting balance sheet date") - day("Fiscal year end")).days / 365
    now = lambda line: known.get(f"{line}.{bs}", known.get(f"{line}.{fy}", 0.0))
    out = {}

    beta = given["IndustryBeta"]
    if "RegressionBeta" in given:
        beta = given["BetaWeight"] * beta + (1 - given["BetaWeight"]) * given["RegressionBeta"]
    r = given["RiskFree"] + beta * given["EquityPremium"] + given["WaccShift"]
    g = given["TerminalGrowth"]

    preferred = known["PreferredBook"]
    equity = book = now("ParentEquity") - preferred
    soft = now("Goodwill") + now("Intangibles")
    ratio = (book - soft) / (now("TotalAssets") - soft) + given["CapitalShift"]
    assets, loans = known[f"TotalAssets.{fy}"], known.get(f"Loans.{fy}")
    value, clock = 0.0, 1 - gone
    for i, y in enumerate(years):
        new = assets * (1 + given[f"GrowthRate.{y}"] + given["GrowthShift"] + given[f"GrowthShock.{y}"])
        middle = (new + assets) / 2
        revenue = middle * (given[f"NetInterestRate.{y}"] + given[f"FeeRate.{y}"])
        lost = middle
        if "LoanShare" in given:
            lent = new * given["LoanShare"]
            lost, loans = (lent + loans) / 2, lent
        profit = revenue * (1 - given[f"CostRatio.{y}"] + given["MarginShift"] + given[f"MarginShock.{y}"]) - lost * given[f"ProvisionRate.{y}"]
        mine = profit * (1 - given[f"TaxRate.{y}"]) * (1 - given["MinorityShare"]) - given["PreferredYearly"]
        ahead = mine
        if i == 0 and bs != fy:
            part = f"NetIncome.{bs}" in known
            ahead = mine - known[f"NetIncome.{bs}"] + known.get(f"PreferredDividends.{bs}", 0) if part else mine * (1 - gone)
        close = ratio * (new - soft) + soft
        paid = equity + ahead - close
        value += paid / (1 + r) ** clock
        out |= {f"Revenue.{y}": revenue, f"CommonIncome.{y}": mine, f"CommonEquity.{y}": close, f"Distributions.{y}": paid}
        assets, equity, last = new, close, clock
        clock += 1
    later = mine * (1 + g) * (1 - g / (r + given["NewReturnSpread"])) / (r - g) if r > g + 1e-6 else NAN
    value += (equity + (later - equity) * given["ReturnKept"]) / (1 + r) ** last

    wait = max((day("Price date") - day("Starting balance sheet date")).days, 0) / 365
    worth = value * (1 + r) ** wait - given["DividendsPaid"] * wait
    share = a_share(worth, given, known, fy)[0]
    if others is None:
        return dict(ValuePerShare=share)
    cap = given["Price"] * given["BasicShares"]
    out |= {"EquityRate": r, "EquityAtBalance": value, "ValuePerShare": share, "MarketToBook": cap / book, "ImpliedReturn": g + (r - g) * cap / book}
    return out


# --- 3. What is not in the workbook -------------------------------------------------

def lattice(value, rate, payout, vol, years, gain, n=500):
    """An American claim on a binomial tree, by plain recursion over dictionaries of moves."""
    dt = years / n
    u = math.exp(vol * math.sqrt(dt))
    p = (math.exp((rate - payout) * dt) - 1 / u) / (u - 1 / u)
    if not (value > 0 and 0 <= p <= 1):
        return NAN, False
    pay = {m: max(gain(value * u ** m), 0.0) for m in range(-n, n + 1)}
    held = {m: pay[m] for m in range(-n, n + 1, 2)}
    for i in range(n - 1, -1, -1):
        wait = {m: math.exp(-rate * dt) * (p * held[m + 1] + (1 - p) * held[m - 1]) for m in range(-i, i + 1, 2)}
        held = {m: max(wait[m], pay[m]) for m in wait}
    return held[0], pay[0] > 0 and pay[0] >= wait[0]


def options_by_hand(given, known):
    whole, shares = known["EnterpriseValue"], known["DilutedCount"]
    y1 = known["OptionPayout"]
    rate, vol, years = math.log(1 + given["OptionRate"]), given["ShareVolatility"] * known["EquityShare"], given["OptionYears"]
    cost, part = whole * given["ExpandShare"] * given["ExpandPrice"], given["ExpandShare"]
    sale = known["SaleValue"]
    grow, close = lambda v: part * v - cost, lambda v: sale - v
    go = lambda gain: lattice(whole, rate, math.log(1 + y1), vol, years, gain)
    out = {"expand": go(grow), "close": go(close), "both": go(lambda v: max(grow(v), close(v)))}
    spend, worth = known["ProjectCost"], known["ProjectCost"] * given["ProjectReturn"] / known["Wacc"]
    out["project"] = lattice(worth, rate, math.log(1 + known["Wacc"]), vol, years, lambda v: v - spend)
    return {k: (v, v / shares, now) for k, (v, now) in out.items()}, out["project"][0] - max(worth - spend, 0)


def draw(given, years, luck):
    """One future: yearly growth, a margin that drifts back, the discount rate and terminal growth."""
    new, left = dict(given), 0.0
    for i, y in enumerate(years):
        a, b = luck.gauss(0, 1), luck.gauss(0, 1)
        link, keep = given["RiskLink"], given["RiskKeep"]
        left = keep * left + given["RiskMargin"] * math.sqrt(1 - keep ** 2) * (link * a + math.sqrt(1 - link ** 2) * b)
        lowest = -0.9 - given[f"GrowthRate.{y}"] - given["GrowthShift"]
        still_open = given["RiskLeft"] if i == 0 else 1
        new[f"GrowthShock.{y}"] = max(given[f"GrowthShock.{y}"] + still_open * given["RiskGrowth"] * a, lowest)
        new[f"MarginShock.{y}"] = given[f"MarginShock.{y}"] + still_open * left
    new["WaccShift"] += given["RiskRate"] * luck.gauss(0, 1)
    new["TerminalGrowth"] += given["RiskTerminal"] * luck.gauss(0, 1)
    return new


def spreads(rows):
    """Standard deviations of every shock, and how the margin's follow growth's and their own past."""
    n = (len(rows[0]) - 2) // 2
    of = list(zip(*rows))
    out = [(statistics.stdev(v), None) for v in of]
    for a, b in [(i, n + i) for i in range(n)] + [(n + i, n + i + 1) for i in range(n - 1)]:
        flat = statistics.stdev(of[a]) < 1e-12 or statistics.stdev(of[b]) < 1e-12
        out.append((0.0 if flat else statistics.correlation(of[a], of[b]), "correlation"))
    return out


def beyond_the_cells(about, given, known, hand, extra):
    """Returns the worst exact gap, and how many standard errors the two simulations are apart at most."""
    gaps = [(0.0, "")]
    if extra["options"]:
        mine, waiting = options_by_hand(given, known)
        for k, (v, each, now) in mine.items():
            theirs = [NAN if x is None else x for x in extra["options"][k]]
            gaps += [(gap(v, theirs[0], True), k), (gap(each, theirs[1], False), k), (0.0 if now == theirs[2] else math.inf, k)]
        theirs = extra["options"]["waiting"]
        gaps.append((gap(waiting, NAN if theirs is None else theirs, True), "waiting"))
    for t in extra["trials"]:
        value = hand(about, given | t["edits"], known, None)["ValuePerShare"]
        gaps.append((gap(value, NAN if t["value"] is None else t["value"], False), "trial"))
    luck = random.Random(20261223)
    years = about["Forecast years"].split()
    values = [hand(about, draw(given, years, luck), known, None)["ValuePerShare"] for _ in range(400)]
    values = [max(v, 0) for v in values if not math.isnan(v)]
    theirs = extra["simulation"]
    # The value's mean hardly feels the margin's spread or memory, so compare the draws themselves.
    keys = [f"{k}.{y}" for k in ("GrowthShock", "MarginShock") for y in years] + ["WaccShift", "TerminalGrowth"]
    n = len(extra["draws"])
    own = [[d[k] for k in keys] for d in (draw(given, years, luck) for _ in range(n))]
    far = 0.0
    for (a, kind), (b, _) in zip(spreads(own), spreads(extra["draws"])):
        error = (1 - a * a) * math.sqrt(2 / n) if kind else a / math.sqrt(n)
        far = max(far, abs(a - b) / error if error > 1e-12 else 0.0 if abs(a - b) < 1e-12 else math.inf)
    if not values or theirs["mean"] is None:
        # Without a figure for debt no future has a value. Both have to say so.
        return max(gaps), far if not values and theirs["mean"] is None and theirs["failed"] == 1 else math.inf
    apart = abs(statistics.fmean(values) - theirs["mean"]) / math.hypot(theirs["sd"] / math.sqrt(len(values)), theirs["error"])
    return max(gaps), max(apart, far)


def figure(x):
    return NAN if x is None else x


def year_to(party, end, name):
    """A party's figure for the twelve months to a date, by adding up its fiscal years day by day."""
    ys = [(date.fromisoformat(y["end"]), figure(y["f"][name])) for y in party["years"]]
    for e, x in ys:
        if abs((e - end).days) <= 10:
            return x
    for (a, x), (b, y) in zip(ys, ys[1:]):
        if a < end < b:
            days = (b - a).days
            late = (end - a).days
            return (x * (days - late) + y * late) / days
    return NAN


def over(a, b):
    return a / b if b > 0 else NAN


def peers_by_hand(me, given, known, fy, peers):
    k, out = me["k"], {}
    ahead, before = me["plan"][k], me["plan"][k - 1]["revenue"] if k else me["start"]("Revenue")
    names = dict(EvRevenue="revenue", EvEbitda="ebitda", EvEbit="ebit", Pe="net_income")
    mine = dict(EvRevenue=ahead["revenue"], EvEbitda=ahead["ebitda"], EvEbit=ahead["ebit"], Pe=ahead["mine"])
    ltm = dict(EvRevenue="Revenue", EvEbitda="Ebitda", EvEbit="OperatingIncome", Pe="NetIncome")
    cols = {}
    for p in peers:
        cap = figure(p["price"]) * figure(p["basic"])
        ev = cap + figure(p["claims"])
        end, prior = me["ends"][k + 1], me["ends"][k]
        cols.setdefault("Growth", []).append(year_to(p, end, "revenue") / year_to(p, prior, "revenue") - 1)
        cols.setdefault("Margin", []).append(figure(p["ltm"]["ebitda"]) / figure(p["ltm"]["revenue"]))
        for m, name in names.items():
            top = cap if m == "Pe" else ev
            cols.setdefault(m, []).append(over(top, figure(p["ltm"][name])))
            cols.setdefault(m + "Ahead", []).append(over(top, year_to(p, end, name)))
    claims = known["MarketEnterprise"] - me["cap"]
    for key, xs in cols.items():
        for p, x in zip(peers, xs):
            out[f"Peer{key}.{p['ticker']}"] = x
        xs = [x for x in xs if not math.isnan(x)]
        q = statistics.quantiles(xs, n=4, method="inclusive") if len(xs) > 1 else xs * 3 or [NAN] * 3
        out |= {f"StatLower.{key}": q[0], f"StatMedian.{key}": q[1], f"StatUpper.{key}": q[2],
                f"StatLow.{key}": min(xs, default=NAN), f"StatHigh.{key}": max(xs, default=NAN),
                f"StatMean.{key}": statistics.fmean(xs) if xs else NAN}
        m = key.removesuffix("Ahead")
        if m not in names or (m == key and f"{ltm[m]}.LTM" not in known):
            continue
        own = mine[m] if m != key else known[f"{ltm[m]}.LTM"]
        for kind, x in zip(("Low", "Mid", "High"), q):
            out[f"Comps{kind}.{key}"] = (x * own - (0 if m == "Pe" else claims)) / given["BasicShares"]
    pairs = [(x, y) for x, y in zip(cols["Growth"], cols["EvEbitdaAhead"]) if not math.isnan(x + y)]
    slope = r2 = value = NAN
    if len(pairs) >= 3:
        slope, start = statistics.linear_regression(*zip(*pairs))
        r2 = statistics.correlation(*zip(*pairs)) ** 2
        value = ((start + slope * (ahead["revenue"] / before - 1)) * ahead["ebitda"] - claims) / given["BasicShares"]
    return out | {"FitSlope": slope, "FitR2": r2, "FitValue": value}


def shares_for(me, price):
    n = me["plain"]
    if me["options"] and price > me["options"][1]:
        n += me["options"][0] * (price - me["options"][1]) / price
    return n


def buyout_by_hand(me, given, known, fy, leases, outside_now):
    k, plan, start, out = me["k"], list(me["plan"]), me["start"], {}
    labels = [fy] + me["years"]
    if len(plan) < k + 5:  # one more year at terminal growth
        last = plan[-1]
        grown = {n: last[n] * (1 + me["g"]) for n in ("revenue", "ebitda", "wear", "capex", "other", "outside")}
        plan.append(grown | dict(working=-last["wc"] * me["g"], tax=last["tax"], earns=last["earns"]))
        labels.append(f"FY{int(labels[-1][2:4]) + 1:02}E")
    held, labels = plan[k:k + 5], labels[k:k + 6]
    # Debt that no filing gives is typed in, and is owed all the same.
    filed = [known[f"{n}.{fy}"] for n in ("ShortDebt", "LongDebt") if f"{n}.{fy}" in known]
    if k:
        at = plan[k - 1]
        ebitda, cash, old = at["ebitda"], at["cash"], (at["debt"] if filed else known["Debt"]) + at["revolver"]
    else:
        ebitda, cash, old = known[f"Ebitda.{fy}"], start("Cash"), sum(filed) if filed else known["Debt"]
    old += given.get("Preferred", 0)
    on_hand = cash + start("ShortInvestments")
    offer = given["Price"] * (1 + given["OfferPremium"])
    shares = offer * shares_for(me, offer)
    lend = max(ebitda, 0)
    loan0 = loan = given["TermTurns"] * lend
    notes, pik = given["NoteTurns"] * lend, given["PikTurns"] * lend
    limit = given["RevolverTurns"] * lend
    raised = loan + notes + pik
    fees, advice = given["DebtFee"] * raised, given["AdviceFee"] * shares
    floor = me["floor"]
    sponsor = shares + old + fees + advice - raised - (on_hand - floor)
    fraction = outside_now / known["MarketEnterprise"]
    keep = (start("LongInvestments") if "BridgeLong" in known else 0.0) - leases
    exit_at = given.get("ExitMultiple", known["ExitMultiple"])
    out |= {"OfferEquity": shares, "SponsorEquity": sponsor}

    note_rate, pik_rate = given["RiskFree"] + given["NoteSpread"], given["RiskFree"] + given["PikSpread"]
    cash, drawn, losses, waiting = floor, 0.0, 0.0, 0.0
    for i, (y, at) in enumerate(zip(labels[1:], held), 1):
        due = min(given["Amortize"] * loan0, loan)
        accrued = pik * pik_rate
        rate = max(given[f"Sofr.{y}"], given["RateFloor"]) + given["TermSpread"]

        # Everything follows from the cash left above the minimum, so search for that.
        def year(spare):
            rev = max(drawn - spare, 0)
            swept = min(given["Sweep"] * max(spare - drawn, 0), loan - due)
            left = loan - due - swept
            end = floor + max(spare - drawn, 0) - swept if spare >= drawn else floor
            mean = (drawn + rev) / 2
            paid = rate * ((loan + left) / 2 + mean) + note_rate * notes + given["RevolverFee"] * max(limit - mean, 0)
            earned = at["earns"] * (cash + end) / 2
            allowed = min(waiting + paid + accrued, 0.3 * max(at["ebitda"], 0) + earned)
            taxable = at["ebitda"] - at["wear"] + earned + at["other"] - fees / 7 - allowed
            used = min(losses, 0.8 * max(taxable, 0))
            tax = at["tax"] * (max(taxable, 0) - used)
            flow = at["ebitda"] + earned + at["other"] - paid - tax - at["outside"] + at["capex"] + at["working"]
            return dict(spare=cash + flow - due - floor, loan=left, drawn=rev, cash=end, paid=paid, tax=tax,
                        waiting=waiting + paid + accrued - allowed, losses=losses - used + max(-taxable, 0))

        lo, hi = -1e14, 1e14
        for _ in range(200):
            mid = (lo + hi) / 2
            lo, hi = (mid, hi) if year(mid)["spare"] > mid else (lo, mid)
        c = year((lo + hi) / 2)
        loan, drawn, cash, waiting, losses = c["loan"], c["drawn"], c["cash"], c["waiting"], c["losses"]
        pik += accrued
        debt = loan + drawn + notes + pik
        worth = exit_at * at["ebitda"] * (1 - fraction) - debt + cash + keep
        times = max(worth, 0) / sponsor if sponsor > 0 else NAN
        out |= {f"BuyoutInterest.{y}": c["paid"], f"BuyoutTax.{y}": c["tax"], f"TermLoan.{y}": loan, f"BuyoutRevolver.{y}": drawn,
                f"BuyoutCash.{y}": cash, f"PikNotes.{y}": pik, f"ExitEquity.{y}": worth, f"Irr.{y}": times ** (1 / i) - 1, f"BuyoutCheck.{y}": 0.0}
    out["SponsorIrr"] = out[f"Irr.{y}"]

    # The highest price, by searching for the one at which the return is what the sponsor wants.
    for key, wanted in [("MaxPrice", given["TargetIrr"]), ("MaxPriceHigh", given["TargetIrr"] - 0.05), ("MaxPriceLow", given["TargetIrr"] + 0.05)]:
        def short(p):
            pay = p * shares_for(me, p)
            return worth / (1 + wanted) ** len(held) - (pay * (1 + given["AdviceFee"]) + old + fees - raised - (on_hand - floor))
        if worth <= 0 or short(0) <= 0:
            out[key] = NAN  # nothing comes back, or no price is low enough
            continue
        lo, hi = 0.0, 1e7
        for _ in range(200):
            mid = (lo + hi) / 2
            lo, hi = (mid, hi) if short(mid) > 0 else (lo, mid)
        out[key] = lo
    return out


def merger_by_hand(me, given, t):
    k, out = me["k"], {}
    price, keep = given["Price"], 1 - given["MarginalTax"]
    offer = figure(t["price"]) * (1 + given["DealPremium"])
    count = figure(t["basic"]) + (t["unvested"] or 0)
    if t["options"] and offer > t["options"][1]:
        count += t["options"][0] * (offer - t["options"][1]) / offer
    paid = offer * count
    fees = given["DealFee"] * paid
    in_stock = given["StockShare"] * paid
    own_cash = min(given["CashUsed"], paid - in_stock + fees, max(me["held"], 0))
    debt = paid - in_stock + fees - own_cash
    before = shares_for(me, price)
    after = before + in_stock / price
    excess = paid - (figure(t["book_equity"]) - (t["goodwill"] or 0))
    write_up = NAN if math.isnan(excess) else given["WriteUp"] * max(excess, 0)
    out |= {"DealEquity": paid, "HoldersShare": before / after, "PfCheck": 0.0 if not math.isnan(excess + figure(t["assets"]) + figure(t["debt"]) + figure(t["cash"])) else NAN,
            "MergerGoodwill": excess - write_up * keep}
    left = write_up
    for i, y in enumerate(me["years"][k:k + 5]):
        if f"Synergies" not in given or f"Phase.{y}" not in given:
            break
        end = me["ends"][k + 1 + i]
        at = me["plan"][k + i]
        shift = 1 + given["TargetShift"]
        saved = given["Synergies"] * (given[f"Phase.{y}"] - (given["IntegrationCost"] if i == 0 else 0))
        wear = left if math.isnan(left) else min(write_up / given["WriteUpLife"], left)
        left -= wear
        drag = debt * (me["kd"] + given["BorrowSpread"]) + own_cash * at["earns"] + wear
        net = at["mine"] + year_to(t, end, "net_income") * shift + (saved - drag) * keep
        alone = at["mine"] / before
        out[f"PfEps.{y}"] = net / after
        out[f"Accretion.{y}"] = net / after / alone - 1 if alone > 0 else NAN
        out[f"DealReturn.{y}"] = (year_to(t, end, "ebit") * shift + saved) * keep / (paid + figure(t["claims"]) + fees)
    return out


def gap(a, b, money):
    """Relative gap. Dollar amounts that should cancel to zero are judged against a million."""
    if math.isnan(a) or math.isnan(b):
        return 0.0 if math.isnan(a) and math.isnan(b) else math.inf
    return abs(a - b) / max(abs(a), abs(b), 1e6 if money else 1e-3)


def verdict(text, v):
    """What a check on the summary should say, from the cells it names and the room it allows."""
    cells = [(m[1], *coordinate_to_tuple(m[2])) for m in re.finditer(r"([A-Za-z]+)!([A-Z]+\d+)", text)]
    seen = [v[c] for c in cells]
    if "ISNUMBER(" in text:
        return "LOOK" if math.isnan(seen[0]) else "OK"
    room = float(re.search(r"<([\d.]+)", text)[1])
    if "ABS(" in text:
        seen = [seen[0] - seen[1]]
    else:
        seen = seen[: len(seen) // 2]
    if any(math.isnan(x) for x in seen):
        return re.search(r'"([^"]+)"\)$', text)[1]
    return "OK" if all(abs(x) < room for x in seen) else "LOOK"


def tabs(rest, tables, values, rows, v):
    """Links, checks and sensitivity tables: what the workbook adds to the model."""
    solved, v, users = v, dict(v), {}
    for at, c in rows.items():
        for r in c["code"].cells if "code" in c else ():
            users.setdefault(r, []).append(at)
    for tab, t in tables:
        left, top, right, bottom = range_boundaries(t.ref)
        across, down = (tab, *coordinate_to_tuple(t.r1)), t.r2 and (tab, *coordinate_to_tuple(t.r2))
        sheet = values[tab]
        corner = rest[(tab, top - 1 if down else top, left - 1)]["formula"]
        answer = (tab, *coordinate_to_tuple(corner[1:]))
        for r in range(top, bottom + 1):
            for c in range(left, right + 1):
                change = {across: float(sheet.cell(top - 1, c).value)}
                if down:
                    change[down] = float(sheet.cell(r, left - 1).value)
                kept = sheet.cell(r, c).value
                key = (tab, r, c)
                if key in rest or not (isinstance(kept, (int, float)) or kept == "#N/A"):
                    raise SystemExit(f"{tab}!{r},{c} is in a table, but holds something of its own")
                v[key] = rerun(rows, users, solved, change, answer)
                rest[key] = dict(key=f"{tab}!{r},{c}", engine=float(kept) if isinstance(kept, (int, float)) else NAN, money=False, formula=None)
    for at, c in rest.items():
        if not c["formula"]:
            continue
        said = values[at[0]].cell(at[1], at[2]).value
        if '"OK"' in c["formula"]:
            if said != verdict(c["formula"], v):
                raise SystemExit(f"{c['key']} says {said}")
        elif '"' not in c["formula"]:
            v[at] = compiled(c).run(v)
        elif said != sentence(c["formula"], at[0], values, v):
            raise SystemExit(f"{c['key']} says {said}")
    return v


def sentence(text, tab, values, v):
    """The two other cells that hold words: the verdict on all checks, and the heading of the range chart."""
    if m := re.fullmatch(r'=IF\(COUNTIF\((\w+):(\w+),"LOOK"\)=0,"([^"]+)","([^"]+)"\)', text):
        seen = [c.value for row in values[tab][f"{m[1]}:{m[2]}"] for c in row]
        return m[4] if "LOOK" in seen else m[3]
    if m := re.fullmatch(r'="([^"]+)"&TEXT\((\w+)!(\w+),"#,##0.00"\)', text):
        return f"{m[1]}{v[(m[2], *coordinate_to_tuple(m[3]))]:,.2f}"
    raise SystemExit(f"nobody checks {text}")


def moved(rows, tables, rest, values, solved):
    """Changes each lever as a person would in Excel. The middle of every table has to be the new value."""
    users = {}
    for at, c in rows.items():
        for r in c["code"].cells if "code" in c else ():
            users.setdefault(r, []).append(at)
    worst = (0.0, "")
    for lever, by in (("TerminalGrowth", 0.004), ("WaccShift", 0.007), ("ExitShift", -0.6), ("ExitMultiple", 1.5)):
        cell = next((at for at, c in rows.items() if c["key"] == lever and c["kind"] == "assumption"), None)
        if cell is None:
            continue
        for tab, t in tables:
            left, top, right, bottom = range_boundaries(t.ref)
            across, down = (tab, *coordinate_to_tuple(t.r1)), t.r2 and (tab, *coordinate_to_tuple(t.r2))
            answer = (tab, *coordinate_to_tuple(rest[(tab, top - 1 if down else top, left - 1)]["formula"][1:]))
            edit = {cell: solved[cell] + by}
            want = rerun(rows, users, solved, edit, answer)
            middle = {across: float(values[tab].cell(top - 1, (left + right) // 2).value)}
            if down:
                middle[down] = float(values[tab].cell((top + bottom) // 2, left - 1).value)
            worst = max(worst, (gap(rerun(rows, users, solved, edit | middle, answer), want, False), f"{lever} moved"))
    return worst


def check(path):
    rows, rest, tables, values, loose = read(path)
    if len(tables) != 2:
        raise SystemExit(f"{path.name} has {len(tables)} sensitivity tables")
    solved, _ = recalculate(rows, loose)
    v = tabs(rest, tables, values, rows, solved)
    # Words have been checked already; every other formula has a number to compare.
    first = max((gap(v[r], c["engine"], c["money"]), c["key"]) for r, c in {**rows, **rest}.items() if '"' not in str(c["formula"]))
    first = max(first, moved(rows, tables, rest, values, solved))
    engine = {c["key"]: c["engine"] for c in rows.values()}
    # Two missing answers agree, so say how many there are, and never let the answer itself go missing unnoticed.
    missing = sum(math.isnan(x) for x in engine.values())
    if math.isnan(engine["ValuePerShare"]) != (".missing" in path.name):
        raise SystemExit(f"{path.name}: value per share is {engine['ValuePerShare']}")
    beside = Path(path.parent, path.name.split(".")[0] + ".json")
    others = json.loads(beside.read_text()) if beside.exists() else {}
    given = {c["key"]: c["engine"] for c in rows.values() if c["kind"] in ("assumption", "filed")}
    rebuild = bank_by_hand if "CapitalShift" in given else by_hand
    extra = json.loads(path.with_suffix(".json").read_text())
    about = extra["about"]
    hand = rebuild(about, given, engine, others)
    third, apart = beyond_the_cells(about, given, engine, rebuild, extra)
    money = {c["key"]: c["money"] for c in rows.values()}
    if ".missing" in path.name:
        # Python takes a missing figure for the smaller one when it compares, so the rebuild can print a number
        # where there is none. Compare it where the workbook has a number; part 1 has covered the rest.
        hand = {k: x for k, x in hand.items() if k == "ValuePerShare" or not math.isnan(engine[k])}
    second = max((gap(x, engine[k], money[k]), k) for k, x in hand.items())
    return path.name, len(rows), missing, first, second, third, apart, engine["ValuePerShare"], hand["ValuePerShare"]


if __name__ == "__main__":
    files = sorted(Path(sys.argv[1]).glob("*.xlsx"))
    if not files:
        raise SystemExit("no workbooks found")
    bad = 0
    print(f"{'workbook':20}{'cells':>7}{'missing':>9}{'worst recalculated cell':>34}{'worst cell by hand':>34}{'worst option or trial':>24}{'simulations':>13}{'value':>12}")
    with ProcessPoolExecutor(8) as pool:
        for name, n, gone, a, b, c, apart, x, h in pool.map(check, files):
            # Five standard errors: chance alone goes further about once in two million tries.
            ok = a[0] <= LIMIT and b[0] <= LIMIT and c[0] <= LIMIT and apart < 5
            bad += not ok
            print(f"{name:20}{n:7}{gone:9}{a[0]:12.1e} {a[1]:>21}{b[0]:12.1e} {b[1]:>21}{c[0]:12.1e} {c[1]:>11}{apart:9.1f} s.e.{x:12.4f}{'' if ok else f'  MISMATCH ({h:.4f})'}")
    print(f"{len(files) - bad} of {len(files)} workbooks agree to {LIMIT:g}")
    sys.exit(bad > 0)
