"""Checks the engine against two independent calculations.

1. Every formula in each exported workbook is recalculated here, from the inputs
   up, by a small evaluator that shares no code with the engine.
2. The forecast, valuation, peers, buyout and merger are rebuilt by hand below,
   straight from the inputs and the filed figures, without looking at any formula.

Run:  cargo run --release -p tieout-models --example export_all -- OUT
      uv run --with openpyxl python checks/verify.py OUT
"""

import json
import math
import re
import statistics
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

TOKEN = re.compile(r"\s*(?:(\d+(?:\.\d*)?(?:[eE][+-]?\d+)?)|(?:_xlfn\.)?([A-Z]+)\(|D(\d+)|(.))")


class Formula:
    """Turns one spreadsheet formula into a tree of functions of the sheet.

    It knows the few things Tieout writes and refuses anything else, so text in a
    workbook is never run as code.
    """

    def __init__(self, text):
        self.text, self.at = text, 0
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
            self.kind, self.value = "cell", int(cell)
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
        if kind == "call" and value in CALLS:
            args = []
            while not self.next_is(")"):
                if args:
                    self.take(",")
                args.append(self.compare())
            self.take(")")
            return CALLS[value](*args)
        raise ValueError(f"cannot read {self.text!r}")

    def aggregate(self):
        """AGGREGATE(16,6,Da:Db,q): the percentile of the cells that are not errors."""
        parts = []
        for want, after in [("number", ","), ("number", ","), ("cell", ":"), ("cell", ","), ("number", ")")]:
            if self.kind != want:
                raise ValueError(f"cannot read {self.text!r}")
            parts.append(self.value)
            self.step()
            self.take(after)
        if parts[:2] != [16, 6]:
            raise ValueError(f"cannot read {self.text!r}")
        _, _, first, last, q = parts
        return lambda v: percentile([v[r] for r in range(first, last + 1)], q)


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
CALLS = {"IF": choose, "IFERROR": otherwise, "MIN": pick(min), "MAX": pick(max), "EXP": lambda a: lambda v: math.exp(a(v)), "NA": lambda: lambda v: NAN}


def recalculate(rows):
    v, code = {}, {}
    for r, c in rows.items():
        if isinstance(c["formula"], str) and c["formula"].startswith("="):
            v[r] = 0.0
            code[r] = Formula(c["formula"][1:]).run
        else:
            v[r] = float(c["formula"])
    # Plain repeated sweeps in sheet order, as a spreadsheet with iteration on would do.
    for sweep in range(2000):
        moved = False
        for r, f in code.items():
            new, old = f(v), v[r]
            if not (new == old or (math.isnan(new) and math.isnan(old))):
                moved = moved or math.isnan(new) != math.isnan(old) or abs(new - old) > 1e-13 * max(abs(new), 1e-6)
                v[r] = new
        if not moved:
            return v, sweep
        # An error met before its inputs were ready must not stay in a loop.
        if sweep < 5:
            for r in code:
                if math.isnan(v[r]):
                    v[r] = 0.0
    raise SystemExit("no fixed point")


# --- 2. Rebuild the valuation by hand -----------------------------------------------

def by_hand(about, rows, others):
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
    flows, tax0, plan = [], None, []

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
        plan.append(dict(revenue=rev, ebitda=ebit + wear + amort, wear=wear + amort, capex=-capex, working=wc - wc_new,
                         other=given[f"OtherNonOperating.{y}"], outside=c["net"] * minority, tax=tax_rate, earns=rate("CashYield", y),
                         mine=c["mine"], ebit=ebit, cash=cash_end, debt=debt_new, revolver=rev_end, wc=wc_new))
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
    return out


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


def check(path):
    about, rows = read(path)
    v, sweeps = recalculate(rows)
    first = max((gap(v[r], c["engine"], c["money"]), c["key"]) for r, c in rows.items())
    engine = {c["key"]: c["engine"] for c in rows.values()}
    others = json.loads(Path(path.parent, path.name.split(".")[0] + ".json").read_text())
    hand = by_hand(about, rows, others)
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
