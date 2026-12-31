#!/usr/bin/env python3
"""Gives the wrapper and hemod-key in C and in Rust the same input, and compares what they do.

    parity.py [SEED] [ROUNDS]

Makes random command lines from the options that key.rs knows, mistakes in them, and
random dependency lists. Takes about 20 seconds.
"""
import os, random, re, shutil, subprocess, sys, tempfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
C, RUST = f"{ROOT}/shim-c/build", f"{ROOT}/rust/build"
seed, rounds = int(sys.argv[1]) if len(sys.argv) > 1 else 1, int(sys.argv[2]) if len(sys.argv) > 2 else 40
rnd = random.Random(seed)
W = tempfile.mkdtemp(prefix="hemod-parity-")
passed = failed = 0


def run(program, args, stdin=b"", env=None, cwd=W):
    e = {"PATH": os.environ["PATH"], "HOME": "/h", **(env or {})}
    r = subprocess.run([program, *args], input=stdin, capture_output=True, env=e, cwd=cwd)
    # In messages, the one in Rust replaces what isn't text.
    return r.returncode, r.stdout, r.stderr.decode(errors="replace")


def compare(name, args, **how):
    global passed, failed
    c, r = run(f"{C}/{name}", args, **how), run(f"{RUST}/{name}", args, **how)
    # If the input is damaged, C has already printed the answers before that. No one reads them.
    if c == r or (name == "hemod-key" and c[0] == r[0] == 2 and c[2] == r[2]):
        passed += 1
        return c
    failed += 1
    if failed <= 10:
        first = next((i for i, (x, y) in enumerate(zip(c[1].split(b"\n"), r[1].split(b"\n"))) if x != y), 0)
        line = lambda x: (x[0], x[1].split(b"\n")[first:][:1], x[2][-200:])
        print(f"  FAIL  {name} {str(args)[:300]} {str(how)[:200]}\n    C:    {line(c)}\n    Rust: {line(r)}")
    return c


# Every string in the lists of key.rs, so that new options are tried too.
text = open(f"{ROOT}/rust/src/key.rs").read()
words = re.findall(r'"((?:-|\w)[^"\s]*)"', text[: text.index("pub struct Key")])
values = ["", "1", "no", "=", "=1", "@f", "=@f", "a b", "help", "=help", "=native", "/usr/include", "x,-DA", "\t", "\n", "\x01", "\u00e9", "-c", "@"]
names = ["a.cpp", "/x/b.cc", "c.C", "d.c", "e.o", "f.cxx", "a\tb.cpp", "a\nb.cpp", ".cpp", "x.y/z", "x/", "g.c++", "-", "\xff.cpp", "a.cpp.d", ""]


def option():
    w = rnd.choice(words)
    kind = rnd.random()
    if kind < 0.25 and not w.startswith("-"):
        w = rnd.choice(["-f", "-fno-", "-m", "-mno-", "-W", "-Wno-", "-g", "--", ""]) + w
    if rnd.random() < 0.3:
        w += rnd.choice(values)
    if rnd.random() < 0.05:
        w = w[: rnd.randrange(len(w) + 1)]
    return w


def command():
    args = [rnd.choice(["hemocc++"] * 20 + ["/usr/bin/hemocc++", "hemocc", "x/hemocc++x", ""])]
    good = [["-c"], ["-MD"], ["-MF", "x.d"], ["-o", "a.o"], [rnd.choice(names[:4])], ["-MT", "a.o"], ["-O2"], ["-Wall"], ["-fPIC"], ["-DX=1"], ["-I", "/i"], ["-isystem", "/s"], ["-Wp,-DA,-UB"], ["-march=x86-64-v3"]]
    parts = [g for g in good if rnd.random() < 0.93]
    for _ in range(rnd.choice([0, 0, 0, 1, 1, 2, 5])):
        parts.append([option()] + ([rnd.choice(values + names)] if rnd.random() < 0.3 else []))
    if rnd.random() < 0.05:
        parts.append([rnd.choice(names)])
    rnd.shuffle(parts)
    return args + [a for p in parts for a in p]


def raw(s):
    return s.encode("latin-1") if "\xff" in s else s.encode()


def batch(commands, dirs):
    out = b""
    for c in commands:
        out += b"\0".join([raw(rnd.choice(dirs)), str(len(c)).encode(), *map(raw, c)]) + b"\0"
    return out


def damage(data):
    i = rnd.randrange(len(data) + 1)
    return rnd.choice([data[:i], data[:i] + b"\0" + data[i:], data[:i] + data[i + 1 :], data + b"x", data[:i] + bytes([rnd.randrange(256)]) + data[i + 1 :]])


environments = [{}, {"CPATH": ""}, {"CPATH": "/x"}, {"CPLUS_INCLUDE_PATH": "/y"}, {"CCC_OVERRIDE_OPTIONS": "+-O0"}, {"CCC_OVERRIDE_OPTIONS": ""},
                {"SOURCE_DATE_EPOCH": "5"}, {"HEMOD_REAL_CXX": "clang++-23"}, {"HOME": "/other"}, {"CLANG_NO_DEFAULT_CONFIG": "1"}]
keyed = 0
os.makedirs(f"{W}/d/e"); os.symlink("d/e", f"{W}/link")
for i in range(rounds):
    data = batch([command() for _ in range(400)], ["/", "/usr", "/usr/../usr", W, f"{W}/link", f"{W}/d"])
    answer = compare("hemod-key", ["--batch"], stdin=data, env=rnd.choice(environments) if i % 3 else {})
    keyed += len(re.findall(rb"^[0-9a-f]{64}\t", answer[1], re.M))
    for _ in range(4):
        compare("hemod-key", ["--batch"], stdin=damage(data[:3000]))
    for _ in range(3):
        c = [raw(a) for a in command()]
        compare("hemod-key", ["--flags", "-C", rnd.choice(["/", W, "/none"]), "--", *c], env=rnd.choice(environments))
        compare("hemod-key", ["-C", "d", "--", *c])
        compare("hemod-key", c)
compare("hemod-key", ["--batch"], stdin=batch([["hemocc++", "-c", "a.cpp"]], ["d"]) * 3)  # relative
for data in [b"", b"\0", b"\0\0", b"/\0", b"/\x000\0", b"\x000\0", b"/\x000\0\0"]:
    for args in [["--batch"], ["--reads", "/a", "/a", "/a"]]:
        compare("hemod-key", args, stdin=data)
for args in [[], ["--"], ["--flags"], ["-C"], ["-C", "/"], ["--batch", "x"], ["--reads"], ["--reads", "/a", "/b"], ["--flags", "--"], ["-C", "/", "-C", "/", "--", "hemocc++"], ["--flags", "--flags", "--", "x"]]:
    compare("hemod-key", args)

# What compiles read. Files with the work directory in them, in names and contents.
work, real, now = f"{W}/link", f"{W}/d/e", f"{W}/now"
files = []
for i in range(60):
    base = rnd.choice(["", "s/", "s/t/"]) + rnd.choice(["x", "a b", "h#", "d$", "e\\", "u\u00e9", "c:"]) + str(i)
    body = b"".join(rnd.choice([work.encode(), real.encode(), b"/", b"\0WORK\0", b"\n", os.urandom(rnd.randrange(90)), real.encode()[:-1], b"//"]) for _ in range(rnd.randrange(30)))
    for top in (real, now):
        os.makedirs(os.path.dirname(f"{top}/{base}"), exist_ok=True)
        open(f"{top}/{base}", "wb").write(body)
    files.append(base)


def spelled(name):
    top = rnd.choice([work, real, work, real, "../e", f"{W}/d/../d/e", f"{W}//d/e/.", f"{real}/s/.."])
    return rnd.choice([f"{top}/{name}"] * 9 + ["/usr/include/stdio.h", "/usr/include/../include//math.h", f"{W}/none.h", f"{work}/none.h", f"{W}/link/../y.h", "./x/../y", ""])


def escaped(name):
    return name.replace("$", "$$").replace("#", "\\#").replace(" ", "\\ ")


good = 0
for _ in range(rounds * 12):
    data = b""
    for _ in range(rnd.randrange(1, 4)):
        pick = [spelled(rnd.choice(files)) for _ in range(rnd.randrange(12))]
        text = "K.pch:" + "".join(rnd.choice([" ", " \\\n  ", "  "]) + escaped(p) for p in pick if rnd.random() < 0.5) + rnd.choice(["\n", "", "\n\nmore: x\n", "\\", " \\\n"])
        if rnd.random() < 0.05:
            text = rnd.choice(["", "x", "\n", "K.pch :", "a\0b: c", "K:"])
        path = f"{W}/list{rnd.randrange(10**9)}"
        open(path, "w").write(text)
        data += b"\0".join(x.encode() for x in [rnd.choice([work, real, real, real]), path, str(len(pick)), *pick]) + b"\0"
    if rnd.random() < 0.1:
        data = damage(data)
    good += compare("hemod-key", ["--reads", work, real, now], stdin=data)[0] == 0

# The wrapper: which program it runs, and what it says if it can't.
os.makedirs(f"{W}/p1"); os.makedirs(f"{W}/p2"); os.makedirs(f"{W}/p3/clang++")
for p in ("p1/clang", "p2/clang++", "p2/other"):
    open(f"{W}/{p}", "w").write('#!/bin/sh\necho "$0" "$@"\n/usr/bin/env | /bin/grep -v "^_=\\|^PWD=" | /usr/bin/sort\necho e >&2\nexit 7\n'); os.chmod(f"{W}/{p}", 0o755)
open(f"{W}/p1/clang++", "w").write("not a program")
open(f"{W}/p1/broken", "w").write("\x7fELF"); os.chmod(f"{W}/p1/broken", 0o755)
for real_name in [None, "", "other", "clang++", "missing", "broken", "clang++ -m32", f"{W}/p2/other", f"{W}/p1/clang++", f"{W}/none", f"{W}/p3/clang++", "p2/other", "\xff"]:
    for path in ["p1:p2", f"{W}/p3:{W}/p1::{W}/p2", "", f"{W}/p1", ":"]:
        for name in ["hemocc", "hemocc++"]:
            env = {"PATH": path + ":/usr/bin:/bin" if path else path, "HEMOD_DIR": rnd.choice(["", W, "/none"])}
            if real_name is not None:
                env["HEMOD_REAL_CXX"] = env["HEMOD_REAL_CC"] = real_name
            compare(name, rnd.choice([[], ["-c", "a.cpp"], ["", "a b", "*"]]), env={k: os.fsencode(v) for k, v in env.items()})

shutil.rmtree(W)
print(f"  {keyed} compiles got a key, {good} lists of files a checksum")
print(f"parity.py: {passed} passed, {failed} failed")
sys.exit(failed > 0 or keyed == 0 or good == 0)
