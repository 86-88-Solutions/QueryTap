#!/usr/bin/env python3
"""QueryTap against a direct connection: the numbers behind bench/results.md and the docs page.

bench/compare.py summary [results.md] [--json out.json] [--runner TEXT]
    Takes the medians of the `compare` group that bench/run.sh wrote, prints them as a Markdown
    table next to their direct baseline, and writes them as JSON.

bench/compare.py agree run1.json run2.json run3.json [--within 5]
    Checks that runs from different days agree within the given percent on throughput and
    p99 for every case. Exits 1, listing the cases, when they don't. This is the rule for
    publishing: three runs on different days that agree within 5 percent.
"""

import argparse
import json
import statistics
import sys
from datetime import datetime, timezone

COLS = [
    "group", "workload", "db", "clients", "variant", "tps", "avg", "p50", "p95", "p99",
    "cpu", "peak", "dropped", "lagged", "growth",
]
VARIANTS = [
    "direct", "direct-tls", "core", "core-tls", "core-plain", "server", "server-tls",
    "server-plain",
]
NAMES = {
    "direct": "Direct",
    "direct-tls": "Direct, TLS",
    "core": "Desktop engine",
    "core-tls": "Desktop engine, TLS to the database",
    "core-plain": "Desktop engine, store not encrypted",
    "server": "querytapd with 5 live clients",
    "server-tls": "querytapd, TLS to the database",
    "server-plain": "querytapd, store not encrypted",
}


def rows(path):
    out = []
    with open(path) as f:
        for line in f:
            cells = [c.strip() for c in line.strip().strip("|").split("|")]
            if len(cells) == len(COLS) and cells[0] == "compare":
                out.append(dict(zip(COLS, cells)))
    return out


def baseline(variant):
    return "direct-tls" if variant.endswith("-tls") else "direct"


def number(text):
    try:
        return float(text)
    except ValueError:
        return None


def summarize(path, runner):
    found = {}
    for r in rows(path):
        found.setdefault((r["workload"], int(r["clients"]), r["variant"]), []).append(r)
    cases = []
    for (workload, clients, variant), rs in sorted(
        found.items(), key=lambda kv: (kv[0][0], kv[0][1], VARIANTS.index(kv[0][2]))
    ):
        med = {
            col: statistics.median(v for v in (number(r[col]) for r in rs) if v is not None)
            for col in ("tps", "avg", "p50", "p95", "p99")
        }
        cpu = [v for v in (number(r["cpu"]) for r in rs) if v is not None]
        dropped = [v for v in (number(r["dropped"]) for r in rs) if v is not None]
        cases.append({
            "workload": workload,
            "clients": clients,
            "variant": variant,
            "runs": len(rs),
            "tps": med["tps"],
            "avg_ms": med["avg"],
            "p50_ms": med["p50"],
            "p95_ms": med["p95"],
            "p99_ms": med["p99"],
            "proxy_cpu_percent": statistics.median(cpu) if cpu else None,
            # Captures the store could not keep up with. Statements still reach the database.
            "dropped": statistics.median(dropped) if dropped else None,
            "raw_tps": [number(r["tps"]) for r in rs],
            "raw_p99_ms": [number(r["p99"]) for r in rs],
        })
    by_key = {(c["workload"], c["clients"], c["variant"]): c for c in cases}
    for c in cases:
        base = by_key.get((c["workload"], c["clients"], baseline(c["variant"])))
        if base and c["variant"] != base["variant"]:
            c["baseline"] = base["variant"]
            c["tps_share"] = round(c["tps"] / base["tps"], 3) if base["tps"] else None
            c["p99_added_ms"] = round(c["p99_ms"] - base["p99_ms"], 2)
    return {
        "date": datetime.now(timezone.utc).strftime("%Y-%m-%d"),
        "runner": runner,
        "cases": cases,
    }


def markdown(summary):
    lines = [
        "| workload | clients | variant | tps | share of direct | p50 ms | p99 ms | p99 added ms "
        "| dropped captures | runs |",
        "|---|---|---|---|---|---|---|---|---|---|",
    ]
    for c in summary["cases"]:
        share = f"{c['tps_share']:.0%}" if c.get("tps_share") is not None else "-"
        added = f"{c['p99_added_ms']:+.2f}" if "p99_added_ms" in c else "-"
        dropped = f"{c['dropped']:,.0f}" if c.get("dropped") is not None else "-"
        lines.append(
            f"| {c['workload']} | {c['clients']} | {NAMES.get(c['variant'], c['variant'])} | "
            f"{c['tps']:,.0f} | {share} | {c['p50_ms']:.2f} | {c['p99_ms']:.2f} | {added} | "
            f"{dropped} | {c['runs']} |"
        )
    return "\n".join(lines)


def agree(paths, within):
    runs = []
    for path in paths:
        with open(path) as f:
            runs.append({
                (c["workload"], c["clients"], c["variant"]): c for c in json.load(f)["cases"]
            })
    keys = set(runs[0])
    for run in runs[1:]:
        keys &= set(run)
    missing = set().union(*runs) - keys
    apart = []
    for key in sorted(keys):
        for col in ("tps", "p99_ms"):
            values = [run[key][col] for run in runs]
            low, high = min(values), max(values)
            spread = (high / low - 1) * 100 if low else float("inf")
            if spread > within:
                apart.append((key, col, values, spread))
    for (workload, clients, variant), col, values, spread in apart:
        shown = ", ".join(f"{v:g}" for v in values)
        print(f"{workload}, {clients} clients, {variant}: {col} {shown} ({spread:.1f}% apart)")
    for key in sorted(missing):
        print(f"{', '.join(map(str, key))}: not in every run")
    if apart or missing:
        print(f"The runs do not agree within {within:g}%.")
        return 1
    print(f"All {len(keys)} cases agree within {within:g}% on tps and p99 across {len(runs)} runs.")
    return 0


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    sub = parser.add_subparsers(dest="command", required=True)
    s = sub.add_parser("summary")
    s.add_argument("results", nargs="?", default="bench/out/results.md")
    s.add_argument("--json")
    s.add_argument("--runner", default="")
    a = sub.add_parser("agree")
    a.add_argument("runs", nargs="+")
    a.add_argument("--within", type=float, default=5.0)
    args = parser.parse_args()
    if args.command == "summary":
        summary = summarize(args.results, args.runner)
        if not summary["cases"]:
            print(f"No compare rows in {args.results}. Run bench/run.sh with GROUPS_=compare.")
            return 1
        if args.json:
            with open(args.json, "w") as f:
                json.dump(summary, f, indent=2)
                f.write("\n")
        print(markdown(summary))
        return 0
    if len(args.runs) < 2:
        print("Give at least two runs to compare.")
        return 1
    return agree(args.runs, args.within)


if __name__ == "__main__":
    sys.exit(main())
