"""Walk-forward diagnostics. A diagnostic run never changes the shipped case assumptions."""
from collections import defaultdict
from datetime import date
import json
from math import isfinite
from random import Random
from statistics import median
from pathlib import Path
import subprocess
import sys

ISSUERS = "KO AAPL MSFT DAL HD NUE JPM".split()
FIELDS = ("revenue","margin")


def residual(point):
    sales, margin = (point[k] for k in FIELDS)
    return sales["actual"]/sales["forecast"]-1, margin["actual"]-margin["forecast"]


def score(x, band, actual_scale):
    a,b = band
    return [float(a <= x <= b), (b-a)/actual_scale,
            (b-a+20*max(a-x,0,x-b))/actual_scale]


def paired(history, point, rng):
    # Draw pairs jointly from the same issuer and horizon, retaining adjacent annual
    # errors in two-origin blocks. No use of a result before its first publication.
    blocks = [(residual(a),residual(b)) for a,b in zip(history,history[1:]) if b["from"] == a["from"]+1]
    if len(blocks)<5:
        return None
    paths = [rng.choice(blocks) for _ in range(500)]
    draws = [(point["revenue"]["forecast"]*(1+growth),point["margin"]["forecast"]+change)
             for path in paths for growth,change in path]
    bands = [(x[49],x[949]) for x in map(sorted,zip(*draws))]
    both = sum(a[0][0]<0 and a[0][1]<0 and a[1][0]<0 and a[1][1]<0 for a in paths)/len(paths)
    return bands,both


def run(binary,tickers):
    rng=Random(20261223)
    results=defaultdict(list)
    for ticker in tickers:
        report=json.loads(subprocess.check_output([binary,"hindcast",ticker,"--snapshot","--json"]))
        points=report["forecasts"]
        dates={p["from"]:date.fromisoformat(p["filed"]) for p in points}
        for h in (1,3,5):
            group=[p for p in points if p["years_ahead"]==h]
            for point in group[-3:]:
                history=[p for p in group if p["year"] in dates and dates[p["year"]] <= dates[point["from"]]
                         and p["revenue"]["forecast"]>0]
                draw=paired(history,point,rng)
                for j,key in enumerate(FIELDS):
                    x=point[key]
                    scale=x["actual"] if j==0 else 1
                    row={k:abs(x[k]-x["actual"])/scale for k in ("forecast","no_change","rolling")}
                    row["coverage"],row["width"],row["score"]=score(x["actual"],x["band"],scale)
                    if draw:
                        row["paired_coverage"],row["paired_width"],row["paired_score"]=score(x["actual"],draw[0][j],scale)
                        row["joint_miss_two_origins"]=draw[1]
                    assert all(isfinite(v) for v in row.values())
                    results[h,key].append(row)
    print("Latest three origins per issuer and horizon. Errors, widths and scores in % of actual sales or margin points.")
    print("Horizon    Metric       n    Model     Flat   Median   Cover    Width    Score  Paired n   Cover    Width    Score   Joint miss")
    for (h,key),rows in results.items():
        def stat(k):
            v=[r[k] for r in rows if k in r]
            if not v:
                return "     n/a"
            x=sum(v)/len(v) if "coverage" in k or "joint" in k else median(v)
            return f"{x*100:8.2f}"
        base="".join(stat(k) for k in ("forecast","no_change","rolling","coverage","width","score"))
        joint="".join(stat(k) for k in ("paired_coverage","paired_width","paired_score","joint_miss_two_origins"))
        print(f"{h:>5}      {key:<10} {len(rows):>3} {base} {sum('paired_score' in r for r in rows):>8}  {joint}")


if __name__=="__main__":
    run(str(Path(sys.argv[1]).resolve()),sys.argv[2:] or ISSUERS)
