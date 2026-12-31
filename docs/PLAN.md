# Plan and decisions

The first plan had four tools: `oxide`, `lockjaw`, `weld` and `alloy`. Its rules stay as they
are: everything on one computer, nothing left running, records that go stale, no way to skip
a check, nothing reported to Gentoo or upstream. This file has what was changed, and why.

## `alloy`: groups that are found by trying

**The first plan** left out every file with an anonymous namespace, a `static` at file level,
`using namespace` or a macro of its own. Counted on real packages, that leaves 23% of LLVM's
files and 28% of LibreOffice's. Even if those took no time at all, LLVM would not get 1.35x
faster.

**Now** such a file is only a problem next to one that uses the same name. So groups are
found by trying, once for each version of a package:

1. Files can share a group if they have the same options and go into the same library.
2. Each file is compiled alone, as far as Clang's code before optimization (LLVM IR).
3. Groups are compiled the same way. If the compiler finds a clash, the files to blame are
   taken out and tried with others, for up to eight rounds.
4. A group is only accepted if it defines exactly what its files define alone.

**The proof** can't be identical files, as with `hemod`: the optimizer sees more at once and
makes something else of it. But it starts from the same program. For every function, variable
and constant, the code before optimization is the same, down to attributes and types.
Numbers that Clang gives in the order of the file (`.str.7`, `#12`, `!345`, `$_3`) are
replaced by a checksum of what they stand for. Also compared:

- What runs before `main`, and in which order. A group is refused if it would change the
  order within its library.
- A variable that a header gives to each file (`static int n;`) must not become one for all.
- In the installed package: exported symbols, needed libraries, and all other files.

Clang notes that a function can't throw once it has written it, so callers look different
depending on what came first. `alloy-steady` is a small library that is loaded into Clang only
while groups are checked, and turns that off for both sides. `alloy learn` first makes sure
that it works with the compiler.

**In a build** the wrapper `alloycc++` compiles the whole group for its first file, and an
empty file for each of the others. Every object is still there, and the link steps don't
change. So nothing has to rewrite `build.ninja`. If a group fails, or reads other files than
in the check, the wrapper compiles its files one by one and joins them with `ld -r`.

**What a record locks:** the compiler and its libraries, what Clang makes of the options on
this processor, every step in `build.ninja`, and every file that a group reads.

## `lockjaw`: its own pool instead of `steve`

Gentoo's `steve` shares job slots between packages. It needs CUSE in the kernel, which not
every kernel has, and it doesn't look at memory. `lockjaw` uses a plain pipe, which Make 4.4,
Ninja 1.13 and Cargo understand.

- **One pool for all packages.** The first plan had one for each, so four packages at once
  could have run four times the jobs.
- **It looks ahead.** A compiler that just started will still grow. From what finished jobs
  used, `lockjaw` estimates what the running ones will need, and only lets more start if that
  fits as well. Waiting for memory pressure would be too late.
- **Pausing a compiler is the last resort,** and never the only one that runs.
- **No process between builds.** Each package has a helper as long as it compiles. One of
  them leads. If it ends, the next one takes over, and the last one removes the pool.
- **Lost slots come back.** If a killed program held some, they are replaced after a while.

## `weld`: not built

Linking is under 1% of the work in the packages that were measured: 31 s of 4,065 s for KWin,
whose slowest link takes 1.2 s; 0.4 s of 411 s for Poppler; 0.8 s of 946 s for Protobuf. No
package here is built with LTO, so there is nothing for a ThinLTO cache. That would change
with LTO or debug information.

## `oxide`: settings, not a program

- `-g0` changes nothing where no `-g` is set, as here.
- Gentoo has a `pgo` option for GCC, but none for Clang, LLVM or Rust. GCC's is off on all
  three computers. To be measured.
- `libeatmydata` while installing could damage the system in a power cut. Not used.
