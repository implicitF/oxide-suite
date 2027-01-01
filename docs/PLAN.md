# Plan and decisions for `lockjaw` and `alloy`

`hemod` has [its own](../hemod/docs/PLAN.md).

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

**How large a group should be** depends on the number of jobs. Large groups save the most
work, but one that takes too long keeps the whole build waiting at the end. From the amount
of code in each file, `alloy` estimates how long a group will take. Then it simulates the
build with different limits, and takes the best one. For HarfBuzz with 8 jobs it expected
20.2 s, and the build took 21.3 s. More than 12 files in a group hardly help, but need more
memory for each compile.

**The proof** can't be identical files, as with `hemod`: the optimizer sees more at once and
makes something else of it. But it starts from the same program. For every function, variable
and constant, the code before optimization is the same, down to attributes and types.
Numbers that Clang gives in the order of the file (`.str.7`, `#12`, `!345`, `$_3`) are
replaced by a checksum of what they stand for. Also compared:

- What runs before `main`, and in which order. A group is refused if it would change the
  order within a library or program that it goes into. Objects that `alloy` can't look into,
  such as those from C, count if they have a section for such code. In a static library such a
  file is always alone, because the linker would else take it along with the others of its
  group.
- Assembler text outside of functions, and all that Clang notes about a file as a whole. Only
  `.globl` lines may appear in several files, because `<iostream>` has one. A file with a line
  that `alloy` doesn't know is left out, so a new version of Clang can't add something that
  nobody compares.
- A variable that a header gives to each file (`static int n;`) must not become one for all.
- In the installed package: exported symbols, needed libraries, and all other files.

Clang notes that a function can't throw once it has written it, so callers look different
depending on what came first. `alloy-steady` is a small library that is loaded into Clang only
while groups are checked, and turns that off for both sides. `alloy learn` first makes sure
that it works with the compiler.

**In a build** the wrapper `alloycc++` compiles the whole group for one of its files, the
leader, and an empty file for each of the others. Every object is still there, and the link
steps don't change. So nothing has to rewrite `build.ninja`. Sources with relative names, as in
Meson, are included by their whole path, and `-fmacro-prefix-map` gives `__FILE__` its usual
name. If a group fails, or reads other files than in the check, the wrapper compiles its files
one by one and joins them with `ld -r`.

**The order is that of the check.** In C++, the order of files can decide which function a call
means. So the files always stay in the order of the link step, wherever the leader is among
them. The record has a checksum of the text that was checked, and the wrapper compares it. Until
format 3 of the records, the leader was moved to the front after the check. One group in KWin
got other code that way.

**Who leads.** A source or a header may come from another step of the build, and may not be
there yet when the leader is compiled. Compiling the files one by one wouldn't help then, and
the build would fail. So `alloy` reads from `build.ninja` what each compile waits for: all steps
before it, also those that Ninja only keeps in order (`||`), and through any number of names
(`phony`). A file can lead if it waits for everything that the others wait for. If the group has
files that run something before `main`, the leader must be the first of these or come after
it, but before the next such file that isn't in the group. That way the code of every group
only moves towards the end, and no two groups can pass each other. If no file can lead, they
don't form a group. This needs no list of packages, and no change to the build:

- Two sources that are made by steps of their own are never in one group, unless a third file
  waits for both.
- CMake lets all files of a library wait for the same things, so there it hardly matters.
  Meson doesn't. HarfBuzz and Mesa have such files.
- A file that a step makes without saying so is as safe as without groups: who leads waits for
  the same steps as the file that reads it.
- If `build.ninja` has something that `alloy` can't follow, such as `subninja` or steps in an
  included file, there are no groups at all.
- After the build, `compare-package.sh` asks Ninja (`-t missingdeps`) whether a group read a
  file from a step that it doesn't wait for. This doesn't rely on what `alloy` read from
  `build.ninja`.

**What a record locks:** the compiler and its libraries, what Clang makes of the options on this
processor, every step in `build.ninja`, every file that a group reads, and the text of each
group. The directory that the package is built in can be another one. CMake and KDE's KI18n name
some steps and files after its path, so those names don't count, and neither does the path of
Portage's directory for temporary files. Other tools may do the same, such as `qt_add_ui` of Qt.
Then the record only fits where it was made, and the package builds without groups elsewhere.

**Only Clang** can be checked in this way. A computer that builds with GCC can still use
`alloy` for chosen packages, which are then built with Clang, as with `hemod`.

## `lockjaw`: its own pool instead of `steve`

Gentoo's `steve` shares job slots between packages. It needs CUSE in the kernel, which not
every kernel has, and it doesn't look at memory. `lockjaw` uses a plain pipe, which Make 4.4,
Ninja 1.13 and Cargo understand.

- **One pool for all packages.** The first plan had one for each, so four packages at once
  could have run four times the jobs.
- **It looks ahead.** A compiler that just started will still grow. From what finished jobs
  used, now and in the last build of the package, `lockjaw` estimates what the running ones will need, and only lets more start if that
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
