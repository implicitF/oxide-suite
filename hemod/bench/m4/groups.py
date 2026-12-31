#!/usr/bin/env python3
"""Counts how the C++ compiles of configured Ninja builds fall into groups with the same flags.

    groups.py HEMOD_KEY BUILD_DIR...

Prints: C++ compiles, groups, groups of at least 4, compiles in those, compiles that can't have a key.
"""
import collections, json, shlex, subprocess, sys

tool, dirs = sys.argv[1], sys.argv[2:]
units = []
for d in dirs:
    db = subprocess.run(["ninja", "-t", "compdb"], cwd=d, capture_output=True)
    for e in json.loads(db.stdout) if db.returncode == 0 else []: # some packages have a broken build.ninja as test data
        if "hemocc++" not in e["command"] or " -c " not in e["command"]:
            continue
        try:
            words = shlex.split(e["command"])
        except ValueError:
            continue
        at = next((i for i, w in enumerate(words) if w.endswith("hemocc++")), None)
        if at is not None and not {"&&", "||", ";", ">", "|"} & set(words):
            units.append((e["directory"], words[at:]))
data = b"".join(b"\0".join([d.encode(), str(len(w)).encode(), *(x.encode() for x in w)]) + b"\0" for d, w in units)
lines = subprocess.run([tool, "--batch"], input=data, capture_output=True, check=True).stdout.decode(errors="replace").splitlines()
assert len(lines) == len(units)
keys = collections.Counter(l.split("\t")[0] for l in lines)
refused = keys.pop("-", 0)
large = [n for n in keys.values() if n >= 4]
print(len(units), len(keys), len(large), sum(large), refused)
