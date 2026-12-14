#!/usr/bin/env python3
"""Checks bench/out/results.md against the release targets for querytapd.

bench/gate.py [results.md]

Prints a table of the checks and exits 1 when any one fails or its rows are missing. Run
bench/run.sh with GROUPS_="server churn slow soak" first. Targets can be changed with the
environment variables named in TARGETS.
"""

import os
import statistics
import sys

PATH = sys.argv[1] if len(sys.argv) > 1 else "bench/out/results.md"
TARGETS = {
    "MIN_SERVER_SHARE": 0.90,  # querytapd tps against the desktop engine (core)
    "MAX_P99_ADDED_MS": 1.0,  # p99 added at 5,000 statements per second
    "MAX_SOAK_GROWTH_MB": 50,  # memory growth after warm-up in the soak
    "MAX_SLOW_COST": 0.05,  # tps lost to one slow event client
    "MIN_CHURN_SHARE": 0.70,  # new connections per second against direct
}
T = {k: float(os.environ.get(k, v)) for k, v in TARGETS.items()}

COLS = [
    "group", "workload", "db", "clients", "variant", "tps", "avg", "p50", "p95", "p99",
    "cpu", "peak", "dropped", "lagged", "growth",
]


def rows():
    out = []
    with open(PATH) as f:
        for line in f:
            cells = [c.strip() for c in line.strip().strip("|").split("|")]
            if len(cells) != len(COLS) or cells[0] in ("group", "---"):
                continue
            out.append(dict(zip(COLS, cells)))
    return out


ROWS = rows()


def pick(group, workload, variant, clients=None):
    return [
        r for r in ROWS
        if r["group"] == group and r["workload"] == workload and r["variant"] == variant
        and (clients is None or r["clients"] == str(clients))
    ]


def median(rs, col):
    return statistics.median(float(r[col]) for r in rs)


results = []


def check(name, target, measure):
    try:
        ok, value = measure()
    except (ValueError, ZeroDivisionError, statistics.StatisticsError, KeyError):
        ok, value = False, "rows missing"
    results.append((name, target, value, ok))


for c in (10, 50):
    def share(c=c):
        s = median(pick("server", "select-prepared", "server", c), "tps")
        base = median(pick("server", "select-prepared", "core", c), "tps")
        return s / base >= T["MIN_SERVER_SHARE"], f"{s / base:.0%} ({s:.0f} / {base:.0f} tps)"
    check(f"Throughput, {c} clients", f">= {T['MIN_SERVER_SHARE']:.0%} of the desktop engine", share)


def p99():
    s = median(pick("server", "select-prepared-5k", "server"), "p99")
    d = median(pick("server", "select-prepared-5k", "direct"), "p99")
    return s - d <= T["MAX_P99_ADDED_MS"], f"+{s - d:.2f} ms ({s:.2f} vs {d:.2f})"


check("p99 at 5,000/s", f"<= +{T['MAX_P99_ADDED_MS']:g} ms over direct", p99)


def dropped_at_rate():
    rs = pick("server", "select-prepared-5k", "server")
    n = sum(int(r["dropped"]) for r in rs)
    return bool(rs) and n == 0, f"{n} dropped"


check("No lost captures at 5,000/s", "0 dropped", dropped_at_rate)


def soak():
    rs = pick("soak", "select-prepared-2k", "server")
    growth = max(int(r["growth"]) for r in rs)
    n = sum(int(r["dropped"]) for r in rs)
    return growth < T["MAX_SOAK_GROWTH_MB"] and n == 0, f"{growth} MB growth, {n} dropped"


check("Soak at 2,000/s", f"< {T['MAX_SOAK_GROWTH_MB']:g} MB growth, 0 dropped", soak)


def slow():
    base = median(pick("slow", "select-prepared", "server"), "tps")
    rs = pick("slow", "select-prepared", "server-slow")
    s = median(rs, "tps")
    lagged = [r["lagged"].split("/") for r in rs]
    # The fast clients read no lagged message, and querytapd counted a lag: the slow one's.
    fast_ok = all(f == "0" for f, _ in lagged)
    slow_ok = all(int(sl) > 0 for _, sl in lagged)
    cost = 1 - s / base
    ok = cost <= T["MAX_SLOW_COST"] and fast_ok and slow_ok
    seen = ", ".join(f"{f}/{sl}" for f, sl in lagged)
    return ok, f"{cost:.1%} tps lost, lagged fast/server {seen}"


check("One slow event client", f"<= {T['MAX_SLOW_COST']:.0%} tps, slow one lags, others don't", slow)


def churn():
    s = median(pick("churn", "select-connect", "server"), "tps")
    d = median(pick("churn", "select-connect", "direct"), "tps")
    return s / d >= T["MIN_CHURN_SHARE"], f"{s / d:.0%} ({s:.0f} / {d:.0f} per s)"


check("Connection churn", f">= {T['MIN_CHURN_SHARE']:.0%} of direct", churn)

print("| check | target | result | pass |")
print("|---|---|---|---|")
for name, target, value, ok in results:
    print(f"| {name} | {target} | {value} | {'yes' if ok else 'NO'} |")
sys.exit(0 if all(ok for *_, ok in results) else 1)
