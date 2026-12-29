"""Checks the engine against two independent calculations.

1. Every formula on every tab of each exported workbook is recalculated here, once and
   from the inputs up, by a small evaluator that shares no code with the engine. It gives
   up at a circular reference. So is every cell of the tables across two assumptions and
   of the comparison of the cases, by running the whole workbook again.
2. The forecast, valuation, peers, buyout, merger and credit view, or for a bank its
   forecast and equity value, are rebuilt by hand below, straight from the inputs and
   the filed figures, without looking at any formula. So is each case the workbook holds,
   whichever is on show, from the figures typed for it. How far the upside, the downside and
   the stress case go is measured here again from the filed years.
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
from collections import defaultdict
from concurrent.futures import ProcessPoolExecutor
from datetime import date, datetime
from pathlib import Path

import openpyxl
from openpyxl.utils import coordinate_to_tuple, range_boundaries
from openpyxl.utils.datetime import to_excel
from openpyxl.worksheet.formula import DataTableFormula

NAN = float("nan")
LIMIT = 1e-9
MILLION = 1e6  # the workbook holds money and shares in millions


def number(x):
    """What a cell holds as a number, or None. A date is a count of days."""
    if isinstance(x, datetime):
        return float(to_excel(x))
    return float(x) if isinstance(x, (int, float)) else None


# What a tab with tables has, however many of its levers there are.
TABLES = {"Cases": (1,), "Value": (1, 2), "LBO": (6,), "Merger": (2, 4)}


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
                    got = number(v.value)
                    got = NAN if got is None else got
                    words = isinstance(v.value, str) and not v.value.startswith("#")
                    key, kind = named.get(at, (f"{tab.title}!{f.coordinate}", "link"))
                    if kind == "formula" and not str(f.value).startswith("="):
                        raise SystemExit(f"{path.name}: {key} should be a formula, and holds {f.value}")
                    if at in named and kind != "formula" and f.data_type == "f" and f.value != "=NA()" and not BY_CASE.fullmatch(f.value):
                        raise SystemExit(f"{path.name}: {key} should be typed, or taken from the Cases tab, and holds {f.value}")
                    cell = dict(words=words, money=f.number_format.startswith("#,##0"), kind=kind, formula=f.value, engine=got, key=key, tab=tab.title)
                    (model if at in named else rest)[at] = cell
                elif isinstance(f.value, (int, float)):
                    loose[at] = float(f.value)  # what the tables vary, first guesses, what a check allows
    if len(model) != len(named):
        raise SystemExit(f"{path.name}: a cell the Sources tab lists is empty")
    # In the order of the model, which is the order of the Sources tab.
    return {at: model[at] for at in named}, rest, tables, values, loose


# --- 1. Recalculate the workbook ---------------------------------------------------

BY_CASE = re.compile(r"=Cases!\$?([A-Z]+)\$?(\d+)")
TOKEN = re.compile(r"\s*(?:(\d+(?:\.\d*)?(?:[eE][+-]?\d+)?)|(?:_xlfn\.)?([A-Z]+)\(|((?:[A-Za-z]+!)?\$?[A-Z]{1,3}\$?\d+)|(.))")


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
            tab, _, at = cell.replace("$", "").rpartition("!")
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
        if kind == "call" and value == "ISNUMBER" and self.kind == "cell":
            one, before = self.value, (self.at, self.kind, self.value)
            self.step()
            if self.next_is(")"):  # a cell on its own may be empty, which is no number
                self.step()
                self.cells.add(one)
                return lambda v: float(not math.isnan(v.get(one, NAN)))
            self.at, self.kind, self.value = before
        if kind == "call" and value == "SUMPRODUCT":
            a = self.span(self.take_cell())
            self.take(",")
            b = self.span(self.take_cell())
            self.take(")")
            return lambda v: sum(v[x] * v[y] for x, y in zip(a, b, strict=True))
        if kind == "call" and value == "LOOKUP":
            x = self.compare()
            self.take(",")
            floors = self.span(self.take_cell())
            self.take(",")
            answers = self.span(self.take_cell())
            self.take(")")
            return lambda v: look_up(x(v), [(v[a], v[b]) for a, b in zip(floors, answers, strict=True)])
        if kind == "call" and value == "INDEX":
            cells = self.span(self.take_cell())
            self.take(",")
            n = self.compare()
            self.take(")")
            return lambda v: v[cells[int(n(v)) - 1]] if 1 <= n(v) <= len(cells) else NAN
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
        """AGGREGATE(16,6,a:b,q): the percentile of the cells that are not errors. AGGREGATE(1,6,a:b): their mean."""
        what = self.value
        for want in ((1, 16), (6,)):
            if self.kind != "number" or self.value not in want:
                raise ValueError(f"cannot read {self.text!r}")
            self.step()
            self.take(",")
        cells = self.span(self.take_cell())
        if what == 1:
            self.take(")")
            return lambda v: mean([v[c] for c in cells])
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


def mean(values):
    good = [x for x in values if not math.isnan(x)]
    return math.fsum(good) / len(good) if good else NAN


def look_up(x, table):
    """The answer beside the last floor that `x` reaches. The floors have to rise."""
    if any(a >= b for (a, _), (b, _) in zip(table, table[1:])):
        raise SystemExit("a lookup table is out of order")
    return next((answer for floor, answer in reversed(table) if x >= floor), NAN)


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


class Sheet:
    """All the formulas of a workbook that give a number, in an order that has each read only what is done."""

    def __init__(self, cells):
        self.cells = {at: c for at, c in cells.items() if not c.get("words")}
        self.live = {at: compiled(c) for at, c in self.cells.items() if isinstance(c["formula"], str)}
        self.users, self.order = defaultdict(list), []
        state = {}
        for first in self.live:
            stack = [(first, None)]
            while stack:
                at, todo = stack.pop()
                if todo is None:
                    if at in state:
                        continue
                    state[at] = "open"
                    todo = iter(sorted(self.live[at].cells))
                for r in todo:
                    self.users[r].append(at)
                    if r in self.live and r not in state:
                        stack += [(at, todo), (r, None)]
                        break
                    if state.get(r) == "open":
                        raise SystemExit(f"{cells[r]['key']} depends on itself")
                else:
                    state[at] = "done"
                    self.order.append(at)

    def run(self, v):
        """Works out every formula once, from the numbers in `v`."""
        v = dict(v)
        v |= {at: number(c["formula"]) for at, c in self.cells.items() if at not in self.live}
        for at in self.order:
            try:
                v[at] = self.live[at].run(v)
            except KeyError as e:
                raise SystemExit(f"{self.cells[at]['key']} reads {e}, which is empty") from None
        return v

    def after(self, v, change, answers):
        """Some cells of the solved model `v` after some assumptions change: only what follows from them moves."""
        after, todo = set(), list(change)
        while todo:
            for r in self.users.get(todo.pop(), ()):
                if r not in after:
                    after.add(r)
                    todo.append(r)
        before, todo = set(answers), list(answers)
        while todo:
            f = self.live.get(todo.pop())
            for r in f.cells if f else ():
                if r not in before:
                    before.add(r)
                    todo.append(r)
        v = {**v, **change}
        for at in self.order:
            if at in after and at in before:
                v[at] = self.live[at].run(v)
        return {a: v[a] for a in answers}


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

    # Interest on the mean of the two balances of a year, or on the first of them.
    over_year = (lambda a, b: (a + b) / 2) if given["AverageInterest"] == 1 else (lambda a, b: a)
    growth_up, margin_up = given["GrowthShift"], given["MarginShift"]
    g_end = given["TerminalGrowth"]
    y0 = years[0]
    minority = given["MinorityShare"]

    names = ["Receivables", "Inventory", "OtherCurrentAssets", "LeaseAssets", "OtherAssets"]
    owed = ["Payables", "OtherCurrentLiabilities", "LeaseLiabilities", "OtherLiabilities"]
    bal = {k: start(k) for k in names + owed}
    revenue, cash = start("Revenue"), start("Cash")
    gone = (day("Starting balance sheet date") - day("Fiscal year end")).days / 365
    stub = bs != fy and f"Revenue.{bs.split()[0]} {fy}" in known and all(
        f"{line}.{bs}" in known for line in ("Revenue","OperatingIncome","Cash","ParentEquity","NetOperating")
    ) and 0 < start("Revenue",bs.split()[0]+" "+fy) < start("Revenue")
    opening_period = bs if stub else fy
    cash, idle, ppe, soft = [start(k, opening_period) for k in ("Cash", "ShortInvestments", "Ppe", "Intangibles")]
    debt = sum(start(k, opening_period) for k in ("ShortDebt", "LongDebt"))
    has_ppe = f"Ppe.{opening_period}" in known
    revolver, losses = 0.0, given[f"LossesBroughtForward.{y0}"]
    trading_losses = losses
    wc = sum(start(k, opening_period) for k in names) - sum(start(k, opening_period) for k in owed)
    flows, tax0, plan = [], None, []
    deferred = {"OtherAssets": start("DeferredAssets"), "OtherLiabilities": start("DeferredLiabilities")}
    for i, y in enumerate(years):
        partial = i == 0 and stub
        filed = lambda k: start(k, bs) if partial else 0
        span = 1 - gone if partial else 1
        prior = start("Revenue", bs.split()[0] + " " + fy) if partial else 0
        drivers = sum(rate(k, y) for k in ("Volume", "PriceMix", "Currency", "Portfolio"))
        sales = (revenue - prior) * (1 + rate("GrowthRate", y) + drivers + growth_up + given[f"GrowthShock.{y}"])
        rev = sales + filed("Revenue")
        cogs = filed("CostOfRevenue") + sales * rate("CostOfRevenueRate", y)
        costs = sum(rate(k + "Rate", y) for k in ("CostOfRevenue", "Sga", "ResearchDevelopment", "OtherOperating"))
        wear = ppe * rate("DepreciationRate", y) * span
        amort = min(rate("AmortizationYearly", y) * span, max(soft, 0))
        held = sales * given[f"DepreciationInCosts.{y}"] if f"DepreciationInCosts.{y}" in given else wear + amort
        ebit = filed("OperatingIncome") + sales * (1 - costs + margin_up + rate("MarginShock", y) + rate("CostAdjustment", y)) - (wear + amort - held)
        base = cogs if f"CostOfRevenue.{fy}" in known else rev
        new = {k: (v-deferred.get(k,0)) * rev / revenue + deferred.get(k,0) if f"{k}.{fy}" in known else 0 for k,v in bal.items()}
        for k, days, on in [("Receivables", "ReceivableDays", rev), ("Inventory", "InventoryDays", base), ("Payables", "PayableDays", base)]:
            if f"{days}.{y}" in given:
                new[k] = on * given[f"{days}.{y}"] / 365
        wc_new = sum(new[k] for k in names) - sum(new[k] for k in owed)

        w = given[f"CapexFade.{y}"]
        capex = (1 - w) * sales * rate("CapexRate", y) + w * (wear + g_end * ppe * span)
        stock = sales * rate("StockCompRate", y)
        debt_new = debt * (1 + rate("DebtGrowth", y))
        floor = given["MinimumCash"]
        tax_rate = rate("TaxRate", y)

        # Interest and cash depend on each other: bisect on the closing net position instead of making passes.
        def close(cash_end, rev_end):
            earned = span * rate("CashYield", y) * max(over_year(cash, cash_end) + idle, 0)
            paid = span * rate("DebtRate", y) * over_year(debt + revolver, debt_new + rev_end)
            rest = ebit - filed("OperatingIncome") - paid + earned + span * given[f"OtherNonOperating.{y}"]
            pretax = filed("PretaxIncome") + rest
            used = min(losses, given["LossLimit"] * max(pretax, 0))
            net = rest - tax_rate * max(rest - used, 0)
            mine = net * (1 - minority)
            before = (cash + net + wear + amort + stock - (wc_new - wc) - capex
                      - rate("PayoutRate", y) * max(mine, 0) - net * minority + debt_new - debt)
            back = min(rate("BuybackRate", y) * max(mine, 0), max(before - floor - revolver, 0))
            position = before - back - revolver
            return dict(position=position, pretax=pretax, net=net, mine=mine+filed("NetIncome"), used=used, paid=paid+filed("InterestExpense"), earned=earned+filed("InterestIncome"))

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

        sheltered = min(trading_losses, given["LossLimit"] * max(ebit, 0))
        nopat = ebit - tax_rate * (max(ebit, 0) - sheltered)
        trading_losses += max(-ebit, 0) - sheltered
        fcf = nopat + wear + amort - capex - (wc_new - wc)
        if i == 0:
            wc_pace = filed("OperatingCash") - filed("NetIncomeAll") - filed("Depreciation") - (filed("StockComp") if f"StockCompRate.{y}" in given else 0)
            fcf += filed("Depreciation") + filed("Capex") + wc_pace
        flows.append(fcf)
        plan.append(dict(revenue=rev, ebitda=ebit + wear + amort + filed('Depreciation'), wear=wear + amort + filed('Depreciation'), capex=filed('Capex')-capex, working=wc - wc_new,
                         other=given[f"OtherNonOperating.{y}"], outside=c["net"] * minority, tax=tax_rate, earns=rate("CashYield", y),
                         mine=c["mine"], ebit=ebit, cash=cash_end, debt=debt_new, revolver=rev_end, wc=wc_new, paid=c["paid"], stock=stock,
                         rate=rate("DebtRate", y), dividends=-rate("PayoutRate", y) * max(c["mine"], 0)))
        if i == 0:
            tax0 = tax_rate
        for k, v in dict(Revenue=rev, OperatingIncome=ebit, NetIncome=c["mine"], Cash=cash_end, Revolver=rev_end,
                         InterestExpense=c["paid"], InterestIncome=c["earned"], FreeCashFlow=fcf).items():
            out[f"{k}.{y}"] = v
        losses = losses - c["used"] + max(-c["pretax"], 0)
        if has_ppe:
            ppe = ppe + capex - wear
        soft -= amort
        dividend0 = filed("Dividends") - rate("PayoutRate", y) * max(c["mine"]-filed("NetIncome"), 0) if i == 0 else dividend0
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
        flows[0] -= e - tax0 * max(e, 0) + start("Depreciation", bs) + start("Capex", bs) + wc_pace
    elif ytd:
        flows[0] *= ahead
    value, clock = 0.0, 0.0
    for i, f in enumerate(flows):
        span = ahead if i == 0 else 1.0
        value += f / (1 + wacc) ** (clock + span / 2)
        clock += span
    profit = ebit - given["TerminalTax"] * max(ebit, 0)
    ronic = wacc + (1 - given["ReturnFade"]) * max(given["ReturnOnNew"] - wacc, 0)
    perpetual = profit * (1 + g_end) * (1 - g_end / ronic) / (wacc - g_end) if wacc > g_end + given["LeastGap"] else NAN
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
    k = 1 if bs != fy else min((0, 1), key=lambda n: abs((day("Price date") - ends[n]).days))
    options = (given[f"OptionsOutstanding.{fy}"], given[f"OptionsStrike.{fy}"]) if counted else None
    book_now = opening("MinorityEquity") + opening("TemporaryEquity")
    me = dict(k=k, ends=ends, years=years, cap=cap, plain=plain, options=options, plan=plan, start=start, kd=kd, g=g_end, floor=floor, bs=opening_period, held=opening("Cash")+opening("ShortInvestments")-floor, over_year=over_year)
    out |= peers_by_hand(me, given, known, fy, others["peers"])
    borrowings = [f"{k}.{bs}" in known or f"{k}.{fy}" in known for k in ("ShortDebt", "LongDebt")]
    leases = owed_now - opening("ShortDebt") - opening("LongDebt") if any(borrowings) else 0.0
    out |= buyout_by_hand(me, given, known, fy, leases, max(cap * minority / (1 - minority), book_now))
    out |= merger_by_hand(me, given, others["target"])
    out |= {f"EarningsPerShare.{y}": at["mine"] / shares_for(me, given["Price"]) for y, at in zip(years, plan)}
    # Profit filed for six months or more of the first forecast year, whatever its balance sheet lacks.
    late = any(f"Revenue.{n}M {y0[:-1]}" in known for n in (3, 6, 9))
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
    left = given["DistressMultiple"] * (interest - given["DistressCapex"] * plan[0]["capex"])
    left -= given["AdminShare"] * left
    first = min(given["SecuredDebt"], owed)
    second = owed - first + known.get(f"Payables.{bs}", known.get(f"PayablesAccrued.{bs}", 0)) + known.get(f"LeaseLiabilities.{bs}", 0)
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
    later = mine * (1 + g) * (1 - g / (r + given["NewReturnSpread"])) / (r - g) if r > g + given["LeastGap"] else NAN
    value += (equity + (later - equity) * given["ReturnKept"]) / (1 + r) ** last

    wait = max((day("Price date") - day("Starting balance sheet date")).days, 0) / 365
    worth = value * (1 + r) ** wait - given["DividendsPaid"] * wait
    share, plain, counted = a_share(worth, given, known, fy)
    if others is None:
        return dict(ValuePerShare=share)
    me = dict(plain=plain, options=(given[f"OptionsOutstanding.{fy}"], given[f"OptionsStrike.{fy}"]) if counted else None)
    out |= {f"EarningsPerShare.{y}": out[f"CommonIncome.{y}"] / shares_for(me, given["Price"]) for y in years}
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
    if math.isnan(sale):
        out["both"] = out["close"] = (NAN, False)
    spend, worth = known["ProjectCost"], known["ProjectCost"] * given["ProjectReturn"] / known["Wacc"]
    out["project"] = lattice(worth, rate, math.log(1 + known["Wacc"]), vol, years, lambda v: v - spend)
    return {k: (v, v / shares, now) for k, (v, now) in out.items()}, out["project"][0] - max(worth - spend, 0)


def draw(given, years, luck, partial):
    """One future: yearly growth, a margin that drifts back, the discount rate and terminal growth."""
    new, left = dict(given), 0.0
    for i, y in enumerate(years):
        a, b = luck.gauss(0, 1), luck.gauss(0, 1)
        link, keep = given["RiskLink"], given["RiskKeep"]
        left = keep * left + given["RiskMargin"] * math.sqrt(1 - keep ** 2) * (link * a + math.sqrt(1 - link ** 2) * b)
        lowest = -0.9 - given[f"GrowthRate.{y}"] - given["GrowthShift"]
        still_open = given["RiskLeft"] if i == 0 and not partial else 1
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
    values = [hand(about, draw(given, years, luck, known.get(f"ReportedSales.{years[0]}",0)>0), known, None)["ValuePerShare"] for _ in range(400)]
    values = [max(v, 0) for v in values if not math.isnan(v)]
    theirs = extra["simulation"]
    # The value's mean hardly feels the margin's spread or memory, so compare the draws themselves.
    keys = [f"{k}.{y}" for k in ("GrowthShock", "MarginShock") for y in years] + ["WaccShift", "TerminalGrowth"]
    n = len(extra["draws"])
    own = [[d[k] for k in keys] for d in (draw(given, years, luck, known.get(f"ReportedSales.{years[0]}",0)>0) for _ in range(n))]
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
    on_hand = cash + start("ShortInvestments",me["bs"] if k else fy)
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
    keep = (start("LongInvestments",me["bs"] if k else fy) if "BridgeLong" in known else 0.0) - leases
    exit_at = given.get("ExitMultiple", known["ExitMultiple"])
    out |= {"OfferEquity": shares, "SponsorEquity": sponsor}

    note_rate, pik_rate = given["RiskFree"] + given["NoteSpread"], given["RiskFree"] + given["PikSpread"]
    cash, drawn, losses, waiting = floor, 0.0, 0.0, 0.0
    funded = True
    yearly_fee = fees / max(given["FeeYears"], 1)
    for i, (y, at) in enumerate(zip(labels[1:], held), 1):
        due = min(given["Amortize"] * loan0, loan)
        accrued = pik * pik_rate
        rate = max(given[f"Sofr.{y}"] + given["FundingBasis"], given["RateFloor"]) + given["TermSpread"]

        # Everything follows from the cash left above the minimum, so search for that.
        def year(spare):
            rev = min(max(drawn - spare, 0), limit)
            swept = min(given["Sweep"] * max(spare - drawn, 0), loan - due)
            left = loan - due - swept
            end = floor + spare - drawn + rev - swept
            mean = me["over_year"](drawn, rev)
            paid = rate * (me["over_year"](loan, left) + mean) + note_rate * notes + given["RevolverFee"] * max(limit - mean, 0)
            earned = at["earns"] * max(me["over_year"](cash, end),0)
            allowed = min(waiting + paid + accrued, given["InterestLimit"] * max(at["ebitda"], 0) + earned)
            taxable = at["ebitda"] - at["wear"] + earned + at["other"] - max(min(yearly_fee, fees - yearly_fee * (i - 1)), 0) - allowed
            used = min(losses, given["LossLimit"] * max(taxable, 0))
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
        funded &= cash >= floor - 0.01
        times = max(worth, 0) / sponsor if sponsor > 0 and funded else NAN
        out |= {f"BuyoutInterest.{y}": c["paid"], f"BuyoutTax.{y}": c["tax"], f"TermLoan.{y}": loan, f"BuyoutRevolver.{y}": drawn,
                f"BuyoutCash.{y}": cash, f"PikNotes.{y}": pik, f"ExitEquity.{y}": worth, f"Irr.{y}": times ** (1 / i) - 1, f"BuyoutCheck.{y}": 0.0}
    out["SponsorIrr"] = out[f"Irr.{y}"]

    # The highest price, by searching for the one at which the return is what the sponsor wants.
    for key, wanted in [("MaxPrice", given["TargetIrr"]), ("MaxPriceHigh", given["TargetIrr"] - 0.05), ("MaxPriceLow", given["TargetIrr"] + 0.05)]:
        def short(p):
            pay = p * shares_for(me, p)
            return worth / (1 + wanted) ** len(held) - (pay * (1 + given["AdviceFee"]) + old + fees - raised - (on_hand - floor))
        if not funded or worth <= 0 or short(0) <= 0:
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
        saved = given["Synergies"] * (given[f"Phase.{y}"] - given["IntegrationCost"] * given[f"IntegrationTiming.{y}"])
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
    """Relative gap. Dollar amounts that should cancel to zero may be a cent out: a bank's
    four trillion cannot be added up in ordinary numbers more closely than a tenth of one."""
    if math.isnan(a) or math.isnan(b):
        return 0.0 if math.isnan(a) and math.isnan(b) else math.inf
    return abs(a - b) / max(abs(a), abs(b), 1e7 if money else 1e-3)


def verdict(text, tab, v):
    """What a check on the summary should say, from the cells it names and the room beside it."""
    at = lambda x: ((x.rpartition("!")[0] or tab), *coordinate_to_tuple(x.rpartition("!")[2]))
    if m := re.fullmatch(r'=IFERROR\(IF\(ABS\(INDEX\(Cases!C(\d+):[A-Z]+\d+,Cases!B(\d+)\)-(\w+!\w+)\)<(\w+),"OK","LOOK"\),"LOOK"\)', text):
        n = int(v["Cases",int(m[2]),2])
        return "OK" if abs(v["Cases",int(m[1]),n+2]-v[at(m[3])]) < v[at(m[4])] else "LOOK"
    if m := re.fullmatch(r'=IF\(ISNUMBER\((\w+!\w+)\),"OK","LOOK"\)', text):
        return "LOOK" if math.isnan(v[at(m[1])]) else "OK"
    if m := re.fullmatch(r'=IFERROR\(IF\(ABS\((\w+!\w+)-(\w+!\w+)\)<(\w+),"OK","LOOK"\),"([^"]+)"\)', text):
        seen, room, without = [v[at(m[1])] - v[at(m[2])]], v[at(m[3])], m[4]
    elif m := re.fullmatch(r'=IFERROR\(IF\(AND\(MAX\((\w+)!([\w:]+)\)<(\w+),MIN\(\1!\2\)>-\3\),"OK","LOOK"\),"([^"]+)"\)', text):
        left, top, right, bottom = range_boundaries(m[2])
        seen = [v[m[1], r, c] for r in range(top, bottom + 1) for c in range(left, right + 1)]
        room, without = v[at(m[3])], m[4]
    else:
        raise SystemExit(f"nobody checks {text}")
    if any(math.isnan(x) for x in seen):
        return without
    return "OK" if all(abs(x) < room for x in seen) else "LOOK"


def corners(tables, rest):
    """Each table: its tab, its edges, the cells it varies, and the formula each of its rows shows."""
    for tab, t in tables:
        left, top, right, bottom = range_boundaries(t.ref)
        across, down = (tab, *coordinate_to_tuple(t.r1)), t.r2 and (tab, *coordinate_to_tuple(t.r2))
        shows = {r: (tab, top - 1 if down else r, left - 1) for r in range(top, bottom + 1)}
        if any(at not in rest for at in shows.values()):
            raise SystemExit(f"a table on {tab} shows nothing")
        yield tab, (left, top, right, bottom), across, down, shows


def tabs(sheet, rest, tables, values, loose):
    """Everything a workbook shows, worked out here: the model, its links, the tables, the checks."""
    edges = list(corners(tables, rest))
    inside = [(tab, r, c) for tab, (left, top, right, bottom), *_ in edges for r in range(top, bottom + 1) for c in range(left, right + 1)]
    # The chart of ranges reads the tables, so whatever follows from them has to wait for them.
    solved = sheet.run(loose | dict.fromkeys(inside, NAN))
    # What each cell is after which change. Tables side by side vary the same, so it is worked out once for both.
    asked = defaultdict(dict)
    for tab, (left, top, right, bottom), across, down, shows in edges:
        kept = values[tab]
        for r in range(top, bottom + 1):
            for c in range(left, right + 1):
                change = {across: float(kept.cell(top - 1, c).value)}
                if down:
                    change[down] = float(kept.cell(r, left - 1).value)
                cell, key = kept.cell(r, c), (tab, r, c)
                said = cell.value
                if key in rest or not (isinstance(said, (int, float)) or said == "#N/A"):
                    raise SystemExit(f"{tab}!{r},{c} is in a table, but holds something of its own")
                asked[tuple(change.items())][key] = shows[r]
                rest[key] = dict(key=f"{tab}!{r},{c}", engine=float(said) if isinstance(said, (int, float)) else NAN, money=cell.number_format.startswith("#,##0"), formula=None)
    found = {}
    for change, wanted in asked.items():
        answers = sheet.after(solved, dict(change), set(wanted.values()))
        found |= {key: answers[at] for key, at in wanted.items()}
    v = sheet.run(loose | found)
    for at, c in rest.items():
        if not c.get("words"):
            continue
        text = c["formula"]
        said = values[at[0]].cell(at[1], at[2]).value
        want = verdict(text, at[0], v) if '"OK"' in text else sentence(text, at[0], values, v)
        if said != want:
            raise SystemExit(f"{c['key']} says {said}, not {want}")
    return v


def sentence(text, tab, values, v):
    """The other cells that hold words: the verdict on all checks, the line under every title,
    the names of the cases, and the heading of the range chart."""
    if m := re.fullmatch(r'=(?:(\w+)!)?(\w+)&" case. Checks: "&(?:(\w+)!)?(\w+)', text):
        return f"{values[m[1] or tab][m[2]].value} case. Checks: {values[m[3] or tab][m[4]].value}"
    if tab == "Cases" and (m := re.fullmatch(r"=INDEX\((\w+):(\w+),\$(\w+)\$(\w+)\)", text)):
        names = [c.value for row in values[tab][f"{m[1]}:{m[2]}"] for c in row]
        return names[int(v[(tab, *coordinate_to_tuple(m[3] + m[4]))]) - 1]
    if tab == "Cases" and (m := re.fullmatch(r"=([A-Z]+)\$(\d+)", text)):
        return values[tab][m[1] + m[2]].value
    if m := re.fullmatch(r'=IF\(COUNTIF\((\w+):(\w+),"LOOK"\)=0,"([^"]+)","([^"]+)"\)', text):
        seen = [c.value for row in values[tab][f"{m[1]}:{m[2]}"] for c in row]
        return m[4] if "LOOK" in seen else m[3]
    if m := re.fullmatch(r'="([^"]+)"&TEXT\((\w+)!(\w+),"#,##0.00"\)', text):
        return f"{m[1]}{v[(m[2], *coordinate_to_tuple(m[3]))]:,.2f}"
    raise SystemExit(f"nobody checks {text}")


def moved(sheet, rows, tables, rest, values, solved, loose):
    """Changes the workbook as a person would in Excel: first the levers, then the case on show.

    The middle of every table has to be what its corner has become, and the comparison has to
    stay as it is, whichever case is chosen."""
    worst = (0.0, "")
    levers = {"TerminalGrowth": 0.004, "WaccShift": 0.007, "ExitShift": -0.6, "ExitMultiple": 1.5, "OfferPremium": 0.03, "TermTurns": -0.7,
              "DealPremium": 0.06, "StockShare": -0.15, "Synergies": 45.0}
    edit = {at: solved[at] + levers[c["key"]] for at, c in rows.items() if c["key"] in levers and at not in sheet.live}
    edges = list(corners(tables, rest))
    tab, (left, top, right, _), across, _, compared = next(e for e in edges if e[0] == "Cases")
    # The switch is the cell with the list to choose from.
    (listed,) = [d for d in values[tab].data_validations.dataValidation if d.type == "list"]
    choice = (tab, *coordinate_to_tuple(str(listed.sqref)))
    cases = {loose[tab, top - 1, c]: c for c in range(left, right + 1)}
    other = 2.0 if solved[choice] != 2 else 3.0
    for change in (edit, edit | {choice: other}):
        corner = {shows[(top + bottom) // 2 if down else bottom] for tab, (_, top, _, bottom), _, down, shows in edges if tab != "Cases"}
        want, stays = sheet.after(solved, change, corner), defaultdict(dict)
        for tab, (left, top, right, bottom), across, down, shows in edges:
            if tab != "Cases":
                row, col = (top + bottom) // 2 if down else bottom, (left + right) // 2
                middle = {across: loose[tab, top - 1, col]} | ({down: loose[tab, row, left - 1]} if down else {})
                stays[tuple(middle.items())][shows[row]] = f"the middle of {tab}!{top}"
        for middle, at in stays.items():
            got = sheet.after(solved, change | dict(middle), at)
            worst = max([worst] + [(gap(got[a], want[a], False), name) for a, name in at.items()])
    if sorted(cases) != [float(i + 1) for i in range(len(cases))] or solved[choice] not in cases or listed.formula1 != f'"{",".join(f"{n:.0f}" for n in sorted(cases))}"':
        raise SystemExit("the cases are not numbered from one")
    for n, c in cases.items():
        now = sheet.after(solved, {choice: n}, compared.values())
        for r, at in compared.items():
            size = MILLION if rest["Cases", r, c]["money"] else 1.0
            worst = max(worst, (gap(now[at] * size, solved["Cases", r, c] * size, rest["Cases", r, c]["money"]), f"case {n:.0f}, line {r}"))
    return worst


def typed_for(rows, rest, loose, n):
    """What the Cases tab holds for case `n`, counted from nought."""
    own = {}
    for c in rows.values():
        if c["kind"] != "formula" and (m := BY_CASE.fullmatch(str(c["formula"]))):
            live = rest["Cases", *coordinate_to_tuple(m[1] + m[2])]["formula"]
            span = re.fullmatch(r"=INDEX\((\w+:\w+),\$\w+\$\d+\)", live)
            left, top, right, _ = range_boundaries(span[1])
            own[c["key"]] = loose.get(("Cases", top + n, left) if left == right else ("Cases", top, left + n), NAN) * (MILLION if c["money"] else 1.0)
    return own


def measured(about, given, known, cases):
    """How far the three cases beside the base go, from the filed years alone.

    One standard deviation of growth and of the margin, at most ten and five points. The
    stress case adds the worst single year of ten, between limits, which fades over three."""
    profit = "PretaxIncome" if "CapitalShift" in given else "OperatingIncome"
    last = int(about["Last annual report"][2:])
    past = [f"FY{y:02}" for y in range(last - 9, last + 1) if f"Revenue.FY{y:02}" in known]
    sales = [known[f"Revenue.{y}"] for y in past]
    margins = [known[f"{profit}.{y}"] / s for y, s in zip(past, sales) if f"{profit}.{y}" in known]
    growth = [b / a - 1 for a, b in zip(sales, sales[1:])]
    up, wider = min(statistics.stdev(growth), 0.10), min(statistics.stdev(margins), 0.05)
    fall = min(max(-min(growth), 0.10), 0.30)
    squeeze = min(max(max(a - b for a, b in zip(margins, margins[1:])), 0.03), 0.15)
    years = about["Forecast years"].split()
    skip = any(f"Revenue.{n}M {years[0][:-1]}" in known for n in (3, 6, 9))
    base, high, low, hard = cases[:4]
    gaps = []
    for key, by in (("GrowthShift", up), ("MarginShift", wider)):
        gaps += [(gap(c[key] - base[key], x, False), f"{key} {name}") for c, x, name in ((high, by, "upside"), (low, -by, "downside"), (hard, -by, "stress"))]
    level = 1.0
    for i, y in enumerate(years):
        grows = lambda c: 1 + c.get(f"GrowthRate.{y}", given[f"GrowthRate.{y}"]) + c["GrowthShift"] + c.get(f"GrowthShock.{y}", given[f"GrowthShock.{y}"])
        level *= grows(hard) / grows(low)
        hit = max(1 - (i - skip) / 3, 0) if i >= skip else 0.0
        shock = lambda c: c.get(f"MarginShock.{y}", given[f"MarginShock.{y}"])
        gaps += [(gap(level, 1 - fall * hit, False), f"stress, revenue {y}"), (gap(shock(hard) - shock(low), -squeeze * hit, False), f"stress, margin {y}")]
    return max(gaps)


def every_case(rows, tables, rest, given, cases, rebuild):
    """Rebuilds each case by hand from what is typed for it, and compares what it gives with the comparison of the cases."""
    worst = (0.0, "")
    tab, (left, top, right, bottom), *_, shows = next(e for e in corners(tables, rest) if e[0] == "Cases")
    size = lambda c: MILLION if c["money"] else 1.0
    for n, col in enumerate(range(left, right + 1)):
        hand = rebuild(given | cases[n])
        for r, at in shows.items():
            # The line is a link to the figure of the model that it compares.
            link = re.fullmatch(r"=(\w+)!(\w+)", rest[at]["formula"])
            key = rows[link[1], *coordinate_to_tuple(link[2])]["key"]
            if key in hand:
                cell = rest[tab, r, col]
                worst = max(worst, (gap(hand[key], cell["engine"] * size(cell), cell["money"]), f"{key}, case {n + 1}"))
    return worst


def check(path):
    rows, rest, tables, values, loose = read(path)
    many = defaultdict(int)
    for tab, _ in tables:
        many[tab] += 1
    if set(many) != {t for t in TABLES if t in values.sheetnames} or any(n not in TABLES[t] for t, n in many.items()):
        raise SystemExit(f"{path.name} has these tables: {dict(many)}")
    sheet = Sheet({**rows, **rest})
    v = tabs(sheet, rest, tables, values, loose)
    # Words have been checked already; every other formula has a number to compare.
    size = lambda c: MILLION if c["money"] else 1.0
    first = max((gap(v[r] * size(c), c["engine"] * size(c), c["money"]), c["key"]) for r, c in {**rows, **rest}.items() if not c.get("words"))
    first = max(first, moved(sheet, rows, tables, rest, values, v, loose))
    # From here on in dollars, as the filings have it.
    for c in rows.values():
        c["engine"] *= size(c)
    engine = {c["key"]: c["engine"] for c in rows.values()}
    # Two missing answers agree, so say how many there are, and never let the answer itself go missing unnoticed.
    missing = sum(math.isnan(x) for x in engine.values())
    if math.isnan(engine["ValuePerShare"]) != (".missing" in path.name):
        raise SystemExit(f"{path.name}: value per share is {engine['ValuePerShare']}")
    beside = Path(path.parent, path.name.split(".")[0] + ".json")
    others = json.loads(beside.read_text()) if beside.exists() else {}
    given = {c["key"]: c["engine"] for c in rows.values() if c["kind"] != "formula"}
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
    if ".missing" not in path.name:
        left, _, right, _ = next(e[1] for e in corners(tables, rest) if e[0] == "Cases")
        cases = [typed_for(rows, rest, loose, n) for n in range(right - left + 1)]
        second = max(second, every_case(rows, tables, rest, given, cases, lambda g: rebuild(about, g, engine, others)))
        # A case changed by hand, or added, is no longer what the filings say.
        if path.name.split(".")[1] not in ("cases", "added"):
            second = max(second, measured(about, given, engine, cases))
    return path.name, len(rows), missing, first, second, third, apart, engine["ValuePerShare"], hand["ValuePerShare"]


if __name__ == "__main__":
    files = sorted(p for p in Path(sys.argv[1]).glob("*.xlsx") if not p.name.startswith("~$"))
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
