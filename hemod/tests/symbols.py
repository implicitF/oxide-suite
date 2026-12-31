#!/usr/bin/env python3
"""Looks for names that mean something else because of a PCH (issue #2).

symbols.py calls PLAN_DIR BUILD_DIR...
    For every compile in PLAN_DIR/index, compares what each function calls and
    refers to, with and without the PCH. This looks at Clang's output before it is
    optimized. An object file can hide a changed call, for example if both
    functions were inlined and do the same.

symbols.py exports REFERENCE IMAGE
    For every program and library in two directories, compares the dynamic symbols
    it exports and needs. Then lists the exports that a library it uses has too:
    the loader would use only one of the two for both.

Prints one line of results, and what differs. Exits with 1 if something does.
"""
import hashlib
import json
import os
import re
import shlex
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor

NAME = re.compile(r'@("(?:[^"\\]|\\.)*"|[\w$.-]+)')
UNNAMED = re.compile(r"\d+\$_\d+")
DROP = {"-c": 0, "-MD": 0, "-MMD": 0, "-MP": 0, "-o": 1, "-MF": 1, "-MT": 1, "-MQ": 1}


def references(ir):
    """What each function and variable in LLVM IR refers to, in order.

    Clang numbers unnamed types, such as those of lambdas, in the order it meets
    them: $_0, $_1. A PCH changes that order, so a checksum of what the
    function refers to replaces the number. Several functions can still have the
    same name, so each name has a list of them.
    """
    lines, texts, found = ir.splitlines(), {}, {}
    # Names of private data, such as @.str.3, are only numbers. Use what is in them.
    for line in lines:
        m = re.match(r'@("[^"]*"|[\w$.-]+) = private .*?(?:constant|global) (.*)', line)
        if m:
            texts[m[1]] = re.sub(r"(, (align|comdat|section).*| #\d+)$", "", m[2])

    def names(text):
        return [texts.get(n, n.strip('"')) for n in NAME.findall(text)]

    current = None
    for line in lines:
        if current is not None:
            if line == "}":
                current = None
            else:
                current += names(line)
        elif line.startswith("define "):
            head = names(line)
            current = head[1:] # such as the function that handles exceptions
            found.setdefault(head[0], []).append(current)
        elif line.startswith("@") and " = private " not in line:
            head = names(line)
            found.setdefault(head[0], []).append(head[1:])
    plain = {n: UNNAMED.sub("$_", n) for name, refs in found.items() for n in [name, *sum(refs, [])]}
    final = {}
    for name, new in plain.items():
        if new != name and name in found:
            new += "#" + hashlib.sha256(repr(sorted([plain[x] for x in r] for r in found[name])).encode()).hexdigest()[:8]
        final[name] = new
    out = {}
    for name, refs in found.items():
        out.setdefault(final[name], []).extend([final[x] for x in r] for r in refs)
    return {name: sorted(refs) for name, refs in out.items()}


def calls(plan_dir, build_dirs):
    index = {tuple(l.split("\t")[:2]) for l in open(plan_dir + "/index").readlines()[2:]} # after two header lines
    clang = os.environ.get("HEMOD_REAL_CXX") or "clang++"
    env = dict(os.environ, CCACHE_DISABLE="1")
    env.pop("HEMOD_DIR", None)
    jobs = []
    for d in build_dirs:
        db = subprocess.run(["ninja", "-t", "compdb"], cwd=d, capture_output=True, text=True)
        if db.returncode: # not a build, such as test data of a package. The planner leaves it out too
            continue
        for entry in json.loads(db.stdout):
            if "hemocc++" not in entry["command"]:
                continue
            argv = shlex.split(entry["command"])
            if os.path.basename(argv[0]) != "hemocc++":
                continue
            tool = os.path.join(os.path.dirname(argv[0]), "hemod-key")
            key = subprocess.run([tool, "-C", entry["directory"], "--", *argv], capture_output=True, text=True, env=env).stdout
            key = tuple(key.rstrip("\n").split("\t"))
            if key in index:
                jobs.append((key, entry["directory"], argv[1:]))
    missing = index - {j[0] for j in jobs}

    def label(source, cwd=None):
        """A short name for a compile: its build directory, if there are several, and its source."""
        name = "/".join(source.split("/")[-2:])
        return f"{os.path.basename(cwd)}: {name}" if cwd and len(build_dirs) > 1 else name

    def look(job):
        (key, source), cwd, args = job
        keep, i = [], 0
        while i < len(args):
            if args[i] in DROP:
                i += DROP[args[i]]
            else:
                keep.append(args[i])
            i += 1
        both = []
        for pch in ([], ["-include-pch", f"{plan_dir}/{key}.pch"]):
            r = subprocess.run([clang, *pch, *keep, "-w", "-S", "-emit-llvm", "-Xclang", "-disable-llvm-passes", "-o", "-"],
                               cwd=cwd, env=env, capture_output=True, text=True)
            if r.returncode:
                return label(source, cwd), 0, [f"doesn't compile {'with' if pch else 'without'} the PCH: {r.stderr.strip()[:300]}"]
            both.append(references(r.stdout))
        a, b = both
        out = []
        for name in sorted(a.keys() | b.keys()):
            if name not in b:
                out.append(f"{name}: only without the PCH")
            elif name not in a:
                out.append(f"{name}: only with the PCH")
            elif a[name] != b[name]:
                x, y = sum(a[name], []), sum(b[name], [])
                gone, new = [n for n in x if n not in y], [n for n in y if n not in x]
                out.append(f"{name}: uses {' '.join(new) or 'the same in another order'} with the PCH"
                           + (f", and {' '.join(gone)} without it" if gone else ""))
        return label(source, cwd), sum(map(len, a.values())), out

    with ThreadPoolExecutor(int(os.environ.get("JOBS") or os.cpu_count())) as pool:
        results = list(pool.map(look, jobs))
    changed = [(s, line) for s, _, out in results for line in out]
    print(f"{len(jobs)} compiles with a PCH, {sum(n for _, n, _ in results)} functions and variables, {len(changed)} changed")
    for key, source in sorted(missing):
        print(f"  {label(source)}: not found in the build directories")
    text = "\n".join(f"  {s}: {line}" for s, line in changed)
    print(subprocess.run(["c++filt"], input=text, capture_output=True, text=True).stdout[:6000], end="\n" if text else "")
    return bool(changed or missing or not jobs)


def binaries(root):
    for base, _, files in os.walk(root):
        for f in files:
            path = os.path.join(base, f)
            if os.path.islink(path) or not os.path.isfile(path):
                continue
            with open(path, "rb") as h:
                head = h.read(18)
            if head[:4] == b"\x7fELF" and head[16] in (2, 3): # a program or library, not an object
                yield os.path.relpath(path, root), path


def dynamic(path):
    """The dynamic symbols of a file: (name with version, type)."""
    out = subprocess.run(["nm", "-D", "--with-symbol-versions", "--format=posix", path], capture_output=True, text=True, check=True).stdout
    return {tuple(l.split()[:2]) for l in out.splitlines()}


def exported(symbols):
    return {(n.split("@")[0], t) for n, t in symbols if t not in "UwvA"}


def exports(reference, image):
    a, b = dict(binaries(reference)), dict(binaries(image))
    lines, shared, count = [f"{n}: only in one of the two builds" for n in sorted(a.keys() ^ b.keys())], [], 0
    own = sorted({os.path.dirname(p) for p in b.values()})
    for name in sorted(a.keys() & b.keys()):
        x, y = dynamic(a[name]), dynamic(b[name])
        count += len(y)
        lines += [f"{name}: {n} ({t}) only {'with' if (n, t) in y else 'without'} hemod" for n, t in sorted(x ^ y)]
        # Templates and inline functions are weak, and are meant to be in several libraries.
        strong = {n for n, t in exported(y) if t in "TDBRGS"}
        ldd = subprocess.run(["ldd", b[name]], capture_output=True, text=True, env=dict(os.environ, LD_LIBRARY_PATH=":".join(own))).stdout
        for lib in re.findall(r"=> (/\S+)", ldd):
            both = strong & {n for n, _ in exported(dynamic(lib))}
            shared += [f"{name}: {n} is also in {os.path.basename(lib)}" for n in sorted(both)]
    print(f"{len(b)} programs and libraries, {count} dynamic symbols, {len(lines)} changed, {len(shared)} also in a library they use")
    for l in lines[:50] + shared[:50]:
        print("  " + l)
    return bool(lines)


if __name__ == "__main__":
    if len(sys.argv) >= 4 and sys.argv[1] == "calls":
        sys.exit(calls(os.path.abspath(sys.argv[2]), sys.argv[3:]))
    if len(sys.argv) == 4 and sys.argv[1] == "exports":
        sys.exit(exports(os.path.abspath(sys.argv[2]), os.path.abspath(sys.argv[3])))
    sys.exit(__doc__)
