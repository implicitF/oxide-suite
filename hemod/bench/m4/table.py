#!/usr/bin/env python3
"""Writes docs/PACKAGES.md from the results in bench/m4/results.

survey.tsv    from survey.sh
compared.tsv  from compare-all.sh
times.tsv     from bench.sh -o: package, jobs, variant, median, compiles with a PCH, all times
reasons.tsv   by hand: package, and why it didn't pass
"""
import collections, csv, pathlib, re, statistics

here = pathlib.Path(__file__).resolve().parent
res = here / "results"

def rows(name, fields=None):
    with open(res / name) as f:
        return list(csv.DictReader(f, fields, delimiter="\t"))

survey = {r["package"]: r for r in rows("survey.tsv")}
compared = {r["package"]: r for r in rows("compared.tsv", ["package", "result", "seconds", "why"])}
reasons = {r["package"]: r["why"] for r in rows("reasons.tsv", ["package", "why"])}
times, fewer, rounds = collections.defaultdict(dict), collections.defaultdict(dict), set()
for r in rows("times.tsv", ["package", "jobs", "variant", "ms", "used", "all"]):
    if r["jobs"] == "8":
        fewer[r["package"]][r["variant"]] = int(float(r["ms"]))
    if r["jobs"] == "32":
        times[r["package"]][r["variant"]] = int(float(r["ms"]))
        rounds.add(len(r["all"].split()))
assert min(rounds) > 1, "one round isn't enough"

def name(p):
    category, package = p.split("/")
    m = re.fullmatch(r"(.*?)-([0-9][^-]*(?:-r[0-9]+)?)", package)
    return f"`{category}/{m[1]}` {m[2]}"

def used(p):
    return f"{survey[p]['planned']} of {survey[p]['compiles']}"

def seconds(ms):
    return f"{ms / 1000:.1f} s" if ms >= 1000 else f"{ms / 1000:.2f} s"

passed = [p for p, r in compared.items() if r["result"] == "pass"]
failed = [p for p, r in compared.items() if r["result"] != "pass"]
timed = sorted((p for p in passed if {"clang", "hemod"} <= times[p].keys()), key=lambda p: times[p]["hemod"] / times[p]["clang"])
faster = [p for p in timed if times[p]["clang"] / times[p]["hemod"] >= 1.05]
others = [p for p in timed if p not in faster]
rest = sorted(p for p in passed if p not in timed)
ok = [r for r in survey.values() if r["result"] == "ok"]
none = sorted(r["package"] for r in ok if r["planned"] == "0")
total, planned = sum(int(r["compiles"]) for r in ok), sum(int(r["planned"]) for r in ok)

out = []
def table(head, lines):
    out.extend(["| " + " | ".join(head) + " |", "|" + "---|" * len(head), *("| " + " | ".join(l) + " |" for l in lines), ""])
def speed(p):
    t = times[p]
    return [name(p), used(p), seconds(t["clang"]), seconds(t["hemod"]), f"{t['clang'] / t['hemod']:.2f}x"]

out += [
    "# Compared packages", "",
    "Made by [`bench/m4/table.py`](../bench/m4/table.py) from the results in [`bench/m4/results`](../bench/m4/results). See Milestone 4 in [PLAN.md](PLAN.md) for what they mean.", "",
    f"{len(ok)} installed packages with C++ code that build with CMake or Meson were looked at. {len(ok) - len(none)} of them would get precompiled headers, for {planned:,} of all {total:,} compiles. "
    f"Those were built with and without them: in {len(passed)}, every file is identical and no function calls anything else. The rest are listed under \"Leave these alone\".", "",
    "**A line here doesn't turn anything on, and doesn't replace a comparison on your own system.** The results hold for exactly these versions, built with Clang 23.1.6 and `-O2 -march=znver5` on one computer.", "",
    "## Identical and faster", "",
    f"Compile and install phases together, with everything `hemod` adds, at 32 jobs on a Ryzen 9 9950X3D. Median of {min(rounds)} to {max(rounds)} rounds, one build at a time.", ""]
table(["Package", "Compiles with a PCH", "Clang", "With `hemod`", "Speedup"], map(speed, faster))
out += ["### By size", "", "The more compiles share a precompiled header, the more likely it pays off. With 32 jobs and fewer than about 40 such compiles, the time to plan and build it usually costs more than it saves.", ""]
sizes = [("80 or more", 80, 10**9), ("40 to 79", 40, 80), ("20 to 39", 20, 40), ("fewer than 20", 0, 20)]
def size(label, low, high):
    x = sorted(times[p]["clang"] / times[p]["hemod"] for p in timed if low <= int(survey[p]["planned"]) < high)
    return [label, str(len(x)), f"{statistics.median(x):.2f}x", f"{x[0]:.2f}x to {x[-1]:.2f}x", str(sum(v >= 1.05 for v in x)), str(sum(v <= 0.95 for v in x))]
table(["Compiles with a PCH", "Packages", "Median", "Range", "At least 5% faster", "At least 5% slower"], (size(*r) for r in sizes))
out += ["## With 8 jobs", "", "The same processor with 8 jobs instead of 32, as a first hint for machines with fewer cores. Their cores are also slower. Milestone 5 in [PLAN.md](PLAN.md#milestone-5-target-hardware-and-rust-port) has times from a ThinkPad T480.", ""]
def both(p):
    t = fewer[p]
    return [name(p), used(p), seconds(t["clang"]), seconds(t["hemod"]), f"{t['clang'] / t['hemod']:.2f}x", f"{times[p]['clang'] / times[p]['hemod']:.2f}x"]
table(["Package", "Compiles with a PCH", "Clang", "With `hemod`", "Speedup", "With 32 jobs"], map(both, sorted(fewer, key=lambda p: fewer[p]["hemod"] / fewer[p]["clang"])))
out += ["## Identical, but not worth it with 32 jobs", "", "Less than 5% faster, or slower.", ""]
table(["Package", "Compiles with a PCH", "Clang", "With `hemod`", "Speedup"], map(speed, others))
out += ["## Identical, not timed", ""]
table(["Package", "Compiles with a PCH"], ([name(p), used(p)] for p in rest))
out += ["## Leave these alone", "", "They didn't pass the comparison.", ""]
missing = [p for p in failed if p not in reasons]
assert not missing, f"no reason for {missing}"
table(["Package", "Compiles with a PCH", "Why"], ([name(p), used(p), reasons[p]] for p in sorted(failed)))
out += ["## No precompiled header", "", "`hemod` finds nothing to share in these, or can't do it safely.", "", ", ".join(name(p) for p in none) + ".", ""]
(here.parent.parent / "docs" / "PACKAGES.md").write_text("\n".join(out))
print(f"{len(passed)} passed, {len(failed)} didn't, {len(faster)} faster, {len(others)} not, {len(rest)} not timed, {len(none)} without a PCH")
