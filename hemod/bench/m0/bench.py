#!/usr/bin/env python3
"""Milestone 0 benchmark: Clang without a PCH against Clang with one umbrella PCH.

Configures an ebuild as the current user in a scratch Portage directory, then
times clean builds of the same configured tree. Nothing is installed and
/etc/portage is not touched. Run it on an otherwise idle machine.

    bench.py --ebuild /var/db/repos/gentoo/<cat>/<pkg>/<pkg>-<ver>.ebuild --work DIR

Variants
  base       no PCH
  pch-first  build the PCH, then start ninja
  pch-graph  the PCH is a ninja edge that the eligible compiles wait for
  ebuild-*   the whole `ebuild ... compile` phase, base and pch-graph

Every build's objects are compared with the first no-PCH build, after removing
debug info. Any difference is listed and makes the script exit with status 1.

Limits: Ninja + CMake packages with one build directory, where every C++
compile has the same flags. It times the compile, not src_install, and doesn't
look for macros set by project headers.
"""
import argparse, collections, getpass, grp, hashlib, json, os, re, resource
import shutil, signal, statistics, subprocess, sys, tempfile, threading, time

MARKER = ".hemod-m0"                                      # marks a --work directory as ours to clear
EDGE = re.compile(r"^build (\S+\.o): (CXX_COMPILER__\S+)([^\n]*)\n((?:  [^\n]*\n)+)", re.M)
GENERATED = re.compile(r"_autogen/|/qrc_|\.qt/")          # moc and rcc output: see the plan, safety rule 4
SIDE_EFFECTS = {"iostream"}                             # adds a symbol to every object: safety rule 5
SYSTEM_HEADER = re.compile(r"^\s*#\s*include\s*<(Q\w+|[a-z_]+)>", re.M)


class Bench:
    def __init__(self, a):
        self.a, self.work = a, os.path.abspath(a.work)
        if os.path.isdir(self.work) and os.listdir(self.work) and not os.path.exists(f"{self.work}/{MARKER}"):
            sys.exit(f"{self.work} is not empty and wasn't made by this script; use a new directory")
        os.makedirs(self.work, exist_ok=True)
        open(f"{self.work}/{MARKER}", "w").close()
        self.shm = tempfile.mkdtemp(prefix="hemod-m0-", dir="/dev/shm")
        self.pch = f"{self.shm}/umbrella.pch"

    def configure(self):
        a = self.a
        cat, pkg = a.ebuild.split("/")[-3:-1]
        pf = os.path.basename(a.ebuild)[: -len(".ebuild")]
        self.builddir = f"{self.work}/pt/portage/{cat}/{pf}"
        self.env = dict(
            os.environ, CCACHE_DISABLE="1", CC="clang", CXX="clang++", MAKEOPTS=f"-j{a.jobs}", NINJAOPTS=f"-j{a.jobs} -l0",
            PORTAGE_TMPDIR=f"{self.work}/pt", PORTAGE_USERNAME=getpass.getuser(),
            PORTAGE_GRPNAME=grp.getgrgid(os.getgid()).gr_name,
            FEATURES="-ccache -buildpkg -userpriv -usersandbox -network-sandbox -ipc-sandbox -pid-sandbox -userfetch -xattr")
        os.makedirs(f"{self.work}/pt", exist_ok=True)
        r = subprocess.run(["ebuild", a.ebuild, "clean", "configure"], env=self.env, capture_output=True, text=True)
        if r.returncode:
            sys.exit(r.stdout[-3000:] + r.stderr[-1000:])
        builds = [d for d, _, f in os.walk(f"{self.builddir}/work") if "build.ninja" in f]
        if len(builds) != 1:
            sys.exit(f"{len(builds)} Ninja build directories; this script handles one")
        self.build = builds[0]
        self.pristine = f"{self.work}/pristine"
        shutil.rmtree(self.pristine, ignore_errors=True)
        shutil.copytree(self.build, self.pristine, symlinks=True)
        self.ninja = open(f"{self.pristine}/build.ninja").read()
        self.edges = list(EDGE.finditer(self.ninja))
        sets = {tuple(self.var(m[4], k) for k in ("DEFINES", "INCLUDES", "FLAGS")) for m in self.edges}
        if len(sets) != 1:
            sys.exit(f"{len(sets)} different flag sets; this script handles one")
        defines, includes, flags = sets.pop()
        rule = re.search(rf"^rule {re.escape(self.edges[0][2])}\n(?:  .*\n)*?  command = (.*)$",
                         open(f"{self.pristine}/CMakeFiles/rules.ninja").read(), re.M)[1]
        # The rule can add options of its own between the two (-DQT_NO_DEBUG, CPPFLAGS); the PCH needs them too.
        extra = re.search(r"\$INCLUDES (.*?)\$FLAGS", rule)
        if not extra:
            sys.exit(f"unexpected compile rule: {rule}")
        self.flags = " ".join((defines, includes, extra[1].replace("$$", "$").strip(), flags))
        self.header = f"{self.work}/umbrella.h"
        names = [h for h in self.headers() if not self.pulls_in(h, a.without)]
        with open(self.header, "w") as f:
            f.write("#pragma once\n" + "".join(f"#include <{h}>\n" for h in names))
        self.skipped = sum(bool(GENERATED.search(m[1])) for m in self.edges)
        print(json.dumps(dict(package=f"{cat}/{pf}", compiles=len(self.edges), with_pch=len(self.edges) - self.skipped,
                              umbrella_headers=len(names))), flush=True)

    @staticmethod
    def var(body, key):
        m = re.search(rf"^  {key} = (.*)$", body, re.M)
        return m[1].replace("$$", "$") if m else ""

    def headers(self):
        """System headers named by at least --min-uses hand-written sources."""
        count = collections.Counter()
        for m in self.edges:
            src = m[3].split()[0]
            if GENERATED.search(m[1]) or not os.path.exists(src):
                continue
            text = re.sub(r"/\*.*?\*/", "", open(src, errors="replace").read(), flags=re.S)
            first = re.search(r"^\s*#\s*(include|define|undef)", text, re.M)
            if first and first[1] != "include":
                sys.exit(f"{src} has #{first[1]} before its first #include; it must not use the PCH")
            count.update(set(SYSTEM_HEADER.findall(text)))
        return sorted(h for h, n in count.items() if n >= self.a.min_uses and h not in SIDE_EFFECTS)

    def pulls_in(self, header, unwanted):
        """Does including this header also read a file called `unwanted`? (safety rule 4)"""
        if not unwanted:
            return False
        r = subprocess.run(f"clang++ {self.flags} -M -x c++ -", shell=True, env=self.env, text=True,
                           input=f"#include <{header}>\n", capture_output=True)
        if r.returncode:
            sys.exit(r.stderr[-1000:])
        return any(os.path.basename(f) == unwanted for f in r.stdout.split())

    def pch_command(self):
        return f"clang++ {self.flags} -fpch-instantiate-templates -c -x c++-header {self.header} -o {self.pch}"

    def restore(self, variant):
        shutil.rmtree(self.build)
        shutil.copytree(self.pristine, self.build, symlinks=True)
        for f in os.listdir(self.shm):
            os.remove(f"{self.shm}/{f}")
        if variant == "base":
            return
        graph = variant == "pch-graph"

        def add(m):
            if GENERATED.search(m[1]):
                return m[0]
            deps = m[3] + ((" " if "||" in m[3] else " || ") + self.pch if graph else "")
            return f"build {m[1]}: {m[2]}{deps}\n" + re.sub(
                r"^(  FLAGS = .*)$", lambda k: f"{k[1]} -include-pch {self.pch}", m[4], flags=re.M)

        text = EDGE.sub(add, self.ninja)
        if graph:
            text += f"\nrule HEMOD_PCH\n  command = {self.pch_command().replace('$', '$$')}\nbuild {self.pch}: HEMOD_PCH {self.header}\n"
        path = f"{self.build}/build.ninja"
        st = os.stat(path)
        with open(path, "w") as f:
            f.write(text)
        os.utime(path, ns=(st.st_atime_ns, st.st_mtime_ns))   # or CMake would run again

    def timed(self, cmd, **kw):
        t = time.perf_counter()
        r = subprocess.run(cmd, env=self.env, capture_output=True, text=True, **kw)
        d = time.perf_counter() - t
        if r.returncode:
            sys.exit(r.stdout[-3000:] + r.stderr[-1000:])
        return d

    def run(self, variant):
        self.restore(variant)
        os.sync(); time.sleep(1)
        free = lambda: int(re.search(r"MemAvailable:\s+(\d+)", open("/proc/meminfo").read())[1]) // 1024
        start = low = free()
        stop = threading.Event()

        def watch():
            nonlocal low
            while not stop.wait(0.05):
                low = min(low, free())

        th = threading.Thread(target=watch); th.start()
        cpu = resource.getrusage(resource.RUSAGE_CHILDREN)
        try:
            pch = self.timed(self.pch_command(), shell=True) if variant == "pch-first" else 0.0
            ninja = self.timed(["ninja", "-j", str(self.a.jobs)], cwd=self.build)
        finally:
            stop.set(); th.join()
        end = resource.getrusage(resource.RUSAGE_CHILDREN)
        return dict(pch_s=round(pch, 2), ninja_s=round(ninja, 2), total_s=round(pch + ninja, 2),
                    cpu_s=round(end.ru_utime + end.ru_stime - cpu.ru_utime - cpu.ru_stime, 1), peak_ram_mb=start - low,
                    pch_mb=round(os.path.getsize(self.pch) / 2**20, 1) if os.path.exists(self.pch) else 0)

    def phase(self, variant):
        self.restore(variant)
        marker = f"{self.builddir}/.compiled"
        if os.path.exists(marker):
            os.remove(marker)
        os.sync(); time.sleep(1)
        d = self.timed(["ebuild", self.a.ebuild, "compile"])
        if not os.path.exists(marker):
            sys.exit("the compile phase did not finish")
        return dict(total_s=round(d, 2))

    def outputs(self):
        out = {}
        for d, _, files in os.walk(self.build):
            for f in files:
                p = os.path.join(d, f)
                if (f.endswith(".o") or ".so" in f) and not os.path.islink(p):
                    tmp = f"{self.work}/stripped"
                    subprocess.run(["strip", "-g", "-o", tmp, p], check=True)
                    out[os.path.relpath(p, self.build)] = hashlib.sha256(open(tmp, "rb").read()).hexdigest()
        return out


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--ebuild", required=True)
    p.add_argument("--work", required=True, help="scratch directory; holds the Portage work tree")
    p.add_argument("--runs", type=int, default=3)
    p.add_argument("--jobs", type=int, default=os.cpu_count())
    p.add_argument("--min-uses", type=int, default=3)
    p.add_argument("--without", metavar="FILE", help="leave out headers that pull in this file, e.g. qdebug.h")
    signal.signal(signal.SIGTERM, lambda *_: sys.exit("stopped"))   # so the cleanup below runs
    b = Bench(p.parse_args())
    try:
        sys.exit(measure(b))
    finally:
        shutil.rmtree(b.shm, ignore_errors=True)


def measure(b):
    b.configure()
    steps = [("base", b.run, "base"), ("pch-first", b.run, "pch-first"), ("pch-graph", b.run, "pch-graph"),
             ("ebuild-base", b.phase, "base"), ("ebuild-pch-graph", b.phase, "pch-graph")]
    results, bad = collections.defaultdict(list), False
    b.run("base")                                             # warm the page cache; also the reference output
    ref = b.outputs()
    for i in range(b.a.runs):
        for name, fn, variant in steps if i % 2 == 0 else steps[::-1]:
            r = fn(variant)
            got = b.outputs()
            differ = sorted(k for k in ref.keys() | got.keys() if ref.get(k) != got.get(k))
            r["identical"] = f"{len(ref.keys() | got.keys()) - len(differ)}/{len(ref.keys() | got.keys())}"
            if differ:
                bad, r["differ"] = True, differ
            results[name].append(r)
            print(json.dumps(dict(variant=name, **r)), flush=True)
    med = lambda n: statistics.median(r["total_s"] for r in results[n])
    print("\nmedian seconds")
    for name, _, _ in steps:
        ref_name = "ebuild-base" if name.startswith("ebuild") else "base"
        print(f"  {name:17}{med(name):7.2f}   {med(ref_name) / med(name):.2f}x")
    if bad:
        print("\nWARNING: some builds did not match the no-PCH build; see \"differ\" above")
    return int(bad)


if __name__ == "__main__":
    main()
