#!/usr/bin/env python3
"""Sums up what stats.c noted in several runs of the planner. See planner.sh."""
import statistics, sys

package, jobs, out, *files = sys.argv[1:]
runs = []
for name in files:
    calls, r = [], {}
    for line in open(name):
        f = line.rstrip("\n").split("\t")
        if f[0] == "peak":
            if f[1] != "-": r["memory"] = int(f[1])  # only under limited.sh
        else:
            calls.append((f[0], *map(float, f[1:])))
    planner = next(c for c in calls if c[0] == "planner")
    clang = [c for c in calls if c[0] in ("headers", "arguments", "pch", "test", "compile")]
    pch, test = [c for c in clang if c[0] == "pch"], [c for c in clang if c[0] == "test"]
    first, last = min(c[1] for c in pch), max(c[2] for c in pch)
    r.update({"wall": planner[2] - planner[1], "before": first - planner[1], "pch": last - first, "after": planner[2] - last,
              "own cpu": planner[5], "own MB": planner[6] / 1000, "clang cpu": sum(c[3] for c in clang), "pch cpu": sum(c[3] for c in pch),
              "headers cpu": sum(c[3] for c in clang if c[0] in ("headers", "arguments")), "test cpu": sum(c[3] for c in test),
              "other cpu": planner[3] - planner[5] - sum(c[3] for c in clang), "clang MB": max(c[4] for c in clang) / 1000, "PCHs": len(pch)})
    runs.append(r)
m = {k: statistics.median(r[k] for r in runs) for k in runs[0]}
print(f"  planner alone, median of {len(runs)}: {m['wall']:.0f} ms = {m['before']:.0f} before the PCHs + {m['pch']:.0f} building {m['PCHs']:.0f} + {m['after']:.0f} testing them")
print(f"    processor time: itself {m['own cpu']:.0f} ms, Clang {m['clang cpu']:.0f} (finding headers {m['headers cpu']:.0f}, PCHs {m['pch cpu']:.0f}, tests {m['test cpu']:.0f}), Ninja, hemod-key, checksums and others {m['other cpu']:.0f}")
print(f"    memory: itself {m['own MB']:.0f} MB, largest Clang {m['clang MB']:.0f} MB" + (f", all at once with the PCHs {m['memory']:.0f} MB" if "memory" in m else ""))
if out:
    name = out.removesuffix(".tsv") + ".planner.tsv"
    keys = ["PCHs", "wall", "before", "pch", "after", "own cpu", "clang cpu", "headers cpu", "pch cpu", "test cpu", "other cpu", "own MB", "clang MB", "memory"]
    with open(name, "a") as f:
        if f.tell() == 0:
            print("package", "jobs", *keys, sep="\t", file=f)
        print(package, jobs, *(f"{m[k]:.0f}" if k in m else "-" for k in keys), sep="\t", file=f)
