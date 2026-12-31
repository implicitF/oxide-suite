# `hemod` Development Plan

**Project:** `hemod` (per-ebuild precompiled C++ headers for Gentoo: an upfront planner and a stateless compiler wrapper)  
**Target Platform:** Gentoo Linux (Portage `src_compile` lifecycle)  
**Target Hardware:** computers with 4 to 8 threads, such as ThinkPad T440p and T480 laptops, and small virtual machines  
**Workflow:** Prototype the planner in **Blood** -> measure real packages -> measure on target hardware -> port to **Rust**  
**Status:** Milestone 0 is done (2026-12-29). Milestone 1, the passthrough wrapper and the Portage hooks, is done. Milestone 2, the planner, is done. Milestone 3, strict records and ccache, is done. Milestone 4, many packages, is done: `hemod` pays off most with few jobs, and in packages where many files share headers. Milestone 5 is under way: benchmarks on a ThinkPad T480 and with 2 and 4 cores are done, four gaps in the records are closed, and the planner and the wrapper are ported to Rust. `hemod` is installed on one real system, with two packages so far. Precompiled headers are off unless a package's exact version is in an allowlist and everything is still as in the record of its comparison.

---

## 1. Objective & Design Philosophy

`hemod` speeds up source-based C++ builds on Gentoo without changing the programs they produce. Before a package compiles, it works out which headers the package's files share, compiles those once into a precompiled header (PCH) in RAM, and lets every matching compile load it.

### Core Principles
* **Plan once, up front:** CMake and Meson packages have a complete list of their compiles when `src_configure` ends. `hemod-plan` reads it once, as the compile phase starts.
* **No daemon or sockets:** the planner runs once, for a few seconds, next to the first build steps, and then exits. Compiles wait for it, and after that the index doesn't change any more. It is only removed if a compile reads something that wasn't compared (see step 2).
* **Per-ebuild isolation:** every build has its own directory in `/dev/shm`, deleted when the compile phase ends. PCHs are never shared between ebuilds.
* **Same output:** Clang still does all parsing and code generation. The output matches a normal build only if the safety rules in section 5 are followed, so precompiled headers are off by default, and each package is compared before it gets any.
* **Fall back when unsure:** anything not in the index goes to the real compiler unchanged.

### Target Hardware
`hemod` is for computers where building from source hurts: 4 to 8 threads, often older, with slower cores and less memory. There, compiling the same headers again for every file is a large part of a build.

| | Used for | What it shows |
|---|---|---|
| **32 jobs** on a Ryzen 9 9950X3D | Development, comparisons, and a fast baseline that every change is checked against | The hardest case. Preparing the PCHs usually takes one to three seconds even with that many cores, so small packages lose and only large ones with about 80 or more suitable files win clearly. |
| **2 or 4 cores with two threads each, and 8 GB,** on the same computer | The target, repeatable while developing | With 2 cores, all seven packages that were also measured on the laptop get faster, by 1.11x to 2.17x. With 4 cores, `karchive` breaks even. |
| **A ThinkPad T480**, 4 cores with 8 threads | The numbers that count | All seven packages measured get faster, by 1.07x to 2.27x. |

The laptop gains more than the 9950X3D with the same number of cores, in each of the seven packages. A build takes about four times as long there, but preparing the PCH only about three times in packages with one PCH, so it weighs less. Milestone 5 has the details.

### What It Needs to Run

| Part | Needs |
|---|---|
| The planner, the wrapper and `hemod-key` | Linux with glibc, on any x86-64 processor |
| Building them | Rust 1.90 or newer. Nothing is downloaded. |
| The precompiled headers | Clang 23, the only version that the safety rules were tested with |

* **Older processors work now.** The first planner, in Blood, needed AVX2, so an Intel Haswell or AMD Zen processor or newer. Built with the official Rust 1.99.1, `hemod-key` gives the same keys on emulated Core 2, Nehalem and Ivy Bridge processors, and `hemod-plan` starts there. A whole build on one of them wasn't tested.
* **Build it on the computer that uses it,** or with a Rust that is made for all processors. With `-C target-cpu=native` in `RUSTFLAGS`, as on many Gentoo systems, Rust's own library only fits the processor it was built on, and so does everything built with it.
* **Rust 1.90** is the oldest version in Gentoo's tree. With it, the build works and the planner's own tests pass. Everything else was tested with 1.99.1.
* **Only 64 bit Linux:** the build stops on anything else. It should work on ARM (aarch64), but nobody has tried.

### Decision: No Daemon
The first version of this plan had a background daemon that counted includes as compiles arrived. It was dropped on 2026-12-29 ([hemod#9](https://github.com/implicitF/hemod/issues/9)): with 32 jobs, many compiles start before a daemon has learned anything, and it would add sockets, lifecycle handling and eviction. Milestone 0 got its whole gain without one.

It was to be reconsidered if Milestone 4 found either of two things. It didn't change the decision:
* **Important C++ packages with no build graph up front** do exist: Firefox, LibreOffice, GCC, Boost, Node.js and ICU, for example. A daemon wouldn't help them, for the same reason as before: it learns which headers are shared only once most of the first compiles have started.
* **So many flag groups that their PCHs don't fit in `/dev/shm`:** of 271 packages, only `digikam` came to the limit in "Guardrails", with 30 PCHs and 1.2 GB. The rules in section 5 leave out far more compiles than memory does.

---

## 2. Repository & Binary Layout

```text
hemod/
├── Makefile                # Builds and installs everything
├── bench/
│   ├── m0/                 # Milestone 0: benchmark script and raw results
│   ├── m2/                 # Milestone 2: src_compile with and without hemod
│   ├── m4/                 # Milestone 4: survey, comparison and benchmark of many packages, with results
│   └── m5/                 # Milestone 5: limits to fewer cores and less memory, the planner alone, both planners compared, with results
├── rust/                   # Milestone 5: everything that gets installed, without dependencies
│   ├── Makefile
│   ├── Cargo.toml
│   └── src/
│       ├── bin/
│       │   ├── hemocc.rs   # The wrapper: hemocc and hemocc++ are one program
│       │   ├── hemod-key.rs # Gives the planner access to key.rs and reads.rs
│       │   └── hemod-plan.rs # The planner's options
│       ├── key.rs          # Which compiles may use a PCH, and which may share one
│       ├── reads.rs        # One checksum of everything that a compile read
│       ├── sha256.rs, sys.rs # What Rust's own library doesn't have
│       └── planner/        # The planner, with the same parts as planner-blood
├── shim-c/                 # Milestone 1: the first wrapper, in C. Only for comparison
│   ├── Makefile
│   └── src/
│       ├── main.c          # The wrapper
│       ├── key.c           # Which compiles may use a PCH, and which may share one
│       ├── reads.c         # One checksum of everything that a compile read
│       └── hemod-key.c     # Gives the planner access to key.c and reads.c
├── planner-blood/          # Milestone 2: the first planner, in Blood. Only for comparison
│   ├── package.blood
│   └── src/
│       ├── graph.blood     # Reads the list of compiles, groups them by flags
│       ├── scan.blood      # Finds #include, #define and #undef lines in sources
│       ├── project.blood   # Follows a package's own headers, applies the rules to each source
│       ├── headers.blood   # Picks the system headers for each group
│       ├── index.blood     # Writes the index, keeps to the memory limit
│       ├── record.blood    # Milestone 3: writes a record's lock, and compares a plan with it
│       ├── run.blood       # Runs other programs. The tests replace it
│       └── main.blood      # Puts it together
├── tests/                  # Wrapper, planner, hooks, whole-package comparison, a Gentoo VM, and a slower computer as another VM
├── verified/               # One record per compared package version: the result, and its lock
└── portage/
    ├── bashrc              # pre_src_compile / post_src_compile hooks and cleanup
    ├── hemod.allow         # The versions that may use precompiled headers
    └── env/
        └── hemod.conf      # package.env settings for enabled packages
```

---

## 3. How It Works

Each build uses two places:
* **`/dev/shm/<ebuild-id>/`** holds the PCHs and the index. `<ebuild-id>` is a random name such as `hemod-Xy12Ab34`, made with `mktemp -d`, because `/dev/shm` is open to all users and a predictable name could be taken first.
* **`${T}`**, the package's own temporary directory, holds the umbrella headers and a link, `${T}/hemod`, to the directory above. Everything uses that link, so paths are the same in every build of a package.

The umbrella headers must not be in `/dev/shm`. Clang names them in its dependency files, so if they are deleted after the compile phase, `src_install` recompiles every file that used the PCH. In a prototype that made the whole build slower than without `hemod` (16.7 s against 12.1 s). With the headers in `${T}`, nothing was recompiled ([hemod#16](https://github.com/implicitF/hemod/issues/16)).

### Step 1: Plan (`pre_src_compile`)
The hook in `/etc/portage/bashrc` does the following:
* It checks that the package's exact version is in the allowlist (see "Which Packages"). If not, it stops after the next step, and `hemocc++` only runs Clang. Without a record of the package, it does the same and warns.
* It removes directories left by builds that are gone. This also happens before `pkg_setup`, which always runs as root and so can remove what a build of either user left. Every build holds a shared `flock` on its directory for the whole phase, and a directory is deleted only if that lock is free. The directory itself is locked, not a file in it: root does this check too, and opening something the build user put there could hang it. A directory can be deleted in the moment before its build locks it, so the build then makes a new one. Process IDs can't be used, because Portage gives each phase its own numbering.
* It creates `/dev/shm/<ebuild-id>/`, takes the lock, makes the `${T}/hemod` link, and exports the link's path as `HEMOD_DIR`.
* It starts `hemod-plan` for every directory with a `build.ninja`, and lets the build go on. The planner holds a lock on `/dev/shm/<ebuild-id>/planning` while it works, and `hemocc++` waits for that lock before it looks at the index. The kernel frees the lock however the planner ends, and `hemocc++` gives up after two minutes. So which compiles use a PCH doesn't depend on how fast the planner is. Timing only matters once a compile has read something that wasn't compared: those that had already started keep their PCH, if they pass the same check.

`hemod-plan` does this:

1. **Lists the compiles** with `ninja -t compdb` in every build directory, and with `ninja -t targets all` everything the build will make. Together they take about 40 ms for `kwidgetsaddons`. Most entries aren't compiles (1224 of 1316 here). Commands are shell strings, so it splits them by the shell's quoting rules, and drops any that need a real shell, such as those with `&&` or `>`. Only commands that run `hemocc++` count.
2. **Groups them** by the key in safety rule 1, which it gets from `hemod-key`.
3. **Drops files that can't use a PCH** under the safety rules in section 5, such as generated files and files where macros could change what a shared header means.
4. **Picks the headers** for each group of at least 4 files: the system and framework headers that at least 3 of them always include, directly or through the package's own headers, minus those ruled out in section 5. One run of Clang with `-H -fshow-skipped-includes` shows what they lead to.
5. **Compares everything with the package's record** (see "Records"). If anything is different, it stops here: no index, no PCH.
6. **Builds one umbrella PCH per group**, in parallel if there are several. Clang lists the files it read for each, and those have to be exactly the recorded ones.
7. **Writes the index**, `/dev/shm/<ebuild-id>/index`, last and in one step. It has two header lines, the format and the work directory, and then one `KEY<TAB>SOURCE<TAB>READS` line for each compile. `READS` is the checksum from the record of what that compile read. A group whose PCH failed to build isn't in it. Clang's list of the files in each PCH stays next to it, as `KEY.pch.d`.

If any of this fails, there is no index and the package builds normally. If the record is stale, the build log says what changed and how to compare the package again. What the planner did, and why it left compiles out, is in `${T}/hemod-plan.log`. Its first line also appears in the build log.

**Why next to the build and not before it:** building the PCH takes 1.3 of the planner's 1.5 seconds, on one core. A Qt package starts with two seconds of `moc` runs that leave most cores idle, so the planner costs almost nothing there. Finishing it first gave only 1.39x for `kwidgetsaddons` and 1.35x for `solid` ([hemod#13](https://github.com/implicitF/hemod/issues/13)). It has two consequences:
* The plan must not depend on which generated files exist yet. The planner asks Ninja what the build makes and never looks at those files.
* Ninja goes by the time a compile started. The umbrella headers get a fixed old date, or a compile that waited would look older than its header, and `src_install` would compile everything again.

### Step 2: Compile (`src_compile`)
`hemocc++` works out the key for its own command (safety rule 1) and looks up that key and its source file in the index:
* **Miss, or no index:** `execve` the real compiler with its arguments unchanged.
* **Hit:** run the real compiler with `-include-pch <path>` added. If that fails, run it once more without the PCH, because a problem with a PCH is a hard error in Clang ([hemod#4](https://github.com/implicitF/hemod/issues/4)). The first run's errors aren't shown, because the second run prints them too if they have another cause. It isn't repeated if Clang was killed by a signal. Failed hits are noted with their first error, and the build ends with a warning that points to `${T}/hemod-failed.log`.
* **Only with a normal list:** if `-MF` names a pipe, `-` or `/dev/null`, the compile gets no PCH, because `hemocc++` couldn't read the list again.
* **After a hit,** it checks that the compile read the same files as when the package was compared. It takes the list that Clang wrote for Ninja (`-MF`), leaves out the files in the PCH, and compares one checksum with the index. That checksum covers the path of every file, and the contents of those in the work directory. The planner has already checked the contents of the others. If it differs, `hemocc++` compiles again without the PCH and removes the index, so that no later compile starts with one: the rest of the package probably has the same difference, and would only be compiled twice. Compiles that had already finished with a PCH were checked themselves, so they can stay. The build log says which file was new or different.
* **If a file in the work directory changed while the compile ran,** nobody can say which version it read. So that one is compiled again without the PCH too, but the index stays. A file's change time tells. The kernel's clock for that only moves on every few milliseconds, so `hemocc++` first waits until it is past the exact time, and only then starts Clang. Waiting for its next step isn't enough: since Linux 6.13, some files get the exact time, and that clock is behind ([hemod#43](https://github.com/implicitF/hemod/issues/43)).

`hemocc` always passes C compiles through. It exists so that C and C++ use the same compiler family (see "Which Packages").

**ccache:** a compile that gets a PCH runs with `CCACHE_DISABLE=1`, without `CCACHE_NODISABLE`, which would win over it, and with an empty `CCACHE_PREFIX`. All others use ccache as usual (see "Which Packages").

### Step 3: Clean Up (`post_src_compile`)
The hook deletes `/dev/shm/<ebuild-id>/` and the link, and unsets `HEMOD_DIR`. The umbrella headers stay in `${T}` until Portage removes it.

* **When a build dies or is told to stop,** `post_src_compile` doesn't run. `hemod_setup` therefore sets a trap that cleans up when the phase's shell exits. It ignores further stop signals first, because Portage passes them on and a second one would kill the `rm`.
* **When only the phase is killed with SIGKILL,** the trap can't run, but Portage's die hook does. It is registered at the top level of `bashrc`, except in the `depend` phase, where it would make every package fail. Portage runs it in a separate process where `HEMOD_DIR` is empty, so it finds the directory through `${T}/hemod`. That process is root even when the build ran as the `portage` user, so root may remove that user's directories too, but only if the link belongs to the same user as the directory.
* **When `emerge` itself is killed or the machine crashes,** nothing may run. `/dev/shm` is the host's even under Portage's sandboxes, so the next build removes the leftovers in step 1.
* **Your own hooks** in `/etc/portage/bashrc` keep working if they are defined above the line that loads `hemod`. Hooks defined later, or in `/etc/portage/env/<category>/<package>`, replace `hemod`'s.

### Portage Facts Behind This
Checked against Portage 3.0.83 ([hemod#7](https://github.com/implicitF/hemod/issues/7)):
* The three compile hooks run in one shell process, so a variable exported in the first reaches the compiler.
* Portage's sandbox allows writes to `/dev/shm`. The Milestone 0 ebuild runs built the PCH there with the sandbox active.
* `CXX` from `package.env` applies to every phase, and CMake stores it at configure time. The wrapper must work as a normal compiler when there is no index.
* The real compiler's path has to be configured. `/usr/bin/clang++` doesn't exist on the test machine ([hemod#8](https://github.com/implicitF/hemod/issues/8)).

### Which Packages
**Precompiled headers are off by default.** A package only gets them if all three of these have it:
1. **`package.env`** sets `hemod.conf` for it, which makes it build with `hemocc` and `hemocc++`. On its own, that only means Clang.
2. **The allowlist**, `/etc/portage/hemod.allow`, has its exact `category/package-version`. Nothing in that file is a pattern, so one line can't turn on a package nobody compared. Without the file, no package gets a PCH.
3. **The records**, `/etc/portage/hemod.verified/CATEGORY/PACKAGE-VERSION.txt`, have one for it that still fits. There is no way to skip that check.

`hemod`'s own list is `portage/hemod.allow`. A version may only be in it with a record in `verified/` that passed, which `tests/allowlist.sh` checks. `tests/compare-package.sh --record` writes that record:

| Line | What was compared |
|---|---|
| `used` | How many compiles really used a PCH, noted by a compiler put in between. It has to be as many as planned, or the comparison would prove nothing. |
| `objects`, `installed` | Every object, library and installed file of a build with and without `hemod`, with the same fixed build date. A difference in only the build ID is counted separately, because it is just a checksum of the rest. |
| `calls` | For each compile that got a PCH, what every function calls and refers to with and without it, taken before Clang optimizes. This finds [#1](https://github.com/implicitF/oxide-suite/issues/1) even where the optimizer hides it: if a source's own function loses to one from a PCH header and both do the same, the object stays the same. |
| `exports` | The dynamic symbols of every program and library, and which of them a library it uses exports too. The loader would use only one of the two. |
| `clang`, `flags`, `use`, `hemod` | How the package was built, for people to read. |
| from `lock` to `end` | What the result holds for. The planner checks this part. See below. |

### Records
A comparison only says something about the exact input it was made with. In tests, a user's patch to one source and an updated system header outside the PCH each changed the program, with Clang, the flags and the PCH's headers all unchanged. So a record is a strict lockfile ([hemod#18](https://github.com/implicitF/hemod/issues/18)) of everything that the compiles with a PCH read:

| Line | What has to be the same |
|---|---|
| `compiler`, `program` | Clang's version, and the checksums of `clang`, `libclang-cpp` and `libLLVM`. The first alone wouldn't do: it is a small starter for the other two. |
| `pch` | How many PCHs there are. One that turned out not to be usable is `unused`, with the reason, and isn't built again. |
| `args` | For each PCH, the arguments that Clang gives itself when it compiles one of the sources, from `-###`. They include what Gentoo's files in `/etc/clang` add and what `-march=native` means on this processor. |
| `header`, `file` | The PCH's headers, and every file that Clang read for it, with checksums. |
| `source` | The sources that use it, each with one checksum of everything that its compile read, apart from the files in the PCH. |
| `read` | Every other file those compiles read, from Ninja's dependency log of the compared build, with checksums. The planner goes by the object files there. CMake's own steps read the same sources, and two targets can compile one source with different headers. |
| `made` | Those of them that the build makes, with checksums. They may not exist yet when the planner runs, so it doesn't check them. The checksum in `source` covers them, and these lines are there so that the build log can say which one changed. |

* **All or nothing:** one difference before the build, and the whole package builds with Clang alone. One that only shows during the build ends the use of PCHs there. The build log says what changed, and that the package has to be compared again.
* **Not a difference:** the work directory, in arguments and in the package's own files; the build date in `SOURCE_DATE_EPOCH`; colours and line widths of messages; the paths of outputs. PCHs that this machine leaves out because of `-j` or little memory aren't one either: each compile that still gets a PCH gets the one that was compared.
* **Another version of `hemod`** can have another format, and then refuses the record. The format's number also has to change if PCHs are ever made or used in another way.
* **A record fits one system, not one kind of system.** An update of Clang, GCC, glibc, the kernel headers or Qt makes it stale, and so does another processor with `-march=native`. Other installed packages are enough, too: the virtual system of Milestone 4 has the same builds of Clang, glibc and Qt as the one that made the records, but no `dev-cpp/tbb`. libstdc++ reads TBB's headers if they are there, although nothing depends on them, so every KDE record was stale. That is right, because the compiles do read something else. The ones in `verified/` are examples of what was compared for this project. `tests/compare-package.sh --record` makes one for yours.
* **After an update,** `tests/renew-records.sh --check` compares the checksums in all records with the files on the system, without building or configuring anything. It can't see other flags or USE flags, or what only shows during the build. Without `--check`, it compares the stale packages again. It says so if a new record has other USE flags or fewer compiles with a PCH: on this system, `abseil-cpp` is no longer built for 32 bit, so a new comparison covers only half of the old one, unless `ABI_X86="32 64"` is set.
* **A record has to be usable:** `tests/compare-package.sh` configures the package once more, without its fixed build date, and only keeps the record if that build would accept it. A package that writes the time into a header can't have one.
* **Cost:** on the 9950X3D, the check adds about 20 ms to the planner's 1.7 s for `kwidgetsaddons`, because it runs next to the search for headers. A stale record is noticed after 0.2 s, before any PCH is built. On a T480 that takes 0.8 s.

**What only shows during the build:** the planner checks before the build, and can't know what each compile will read. Until 2026-12-30, a record was still accepted in four such cases. All of them were reproduced with small projects, and in each the object came out different without a message. So `hemocc++` checks each compile again when it is done (see step 2). `tests/plan.sh` has a project for each case, and all objects are now as without `hemod`:
* **A new header hides an old one** ([hemod#35](https://github.com/implicitF/hemod/issues/35)): an update adds a header with the same name to a directory that Clang searches earlier. The same if `__has_include` finds a file that wasn't there.
* **Files made during the build** ([hemod#36](https://github.com/implicitF/hemod/issues/36)), such as the output of `moc` and `uic`. In `kwidgetsaddons`, 73 of the 85 sources with a PCH include some. With a `moc` that writes one more line, the first compile that read its output noticed. The rest of the package was built without PCHs, and all 92 objects were as without `hemod`.
* **Headers that a build step makes without telling Ninja** ([hemod#38](https://github.com/implicitF/hemod/issues/38)).
* **`-MMD`** ([hemod#37](https://github.com/implicitF/hemod/issues/37)) leaves system headers out of the list of what a compile read. CMake and Meson use `-MD`. Compiles with `-MMD`, or without a list, get no PCH.

The check needs no more runs of Clang, because Clang writes that list for Ninja anyway. It took 0.1 to 1.3 ms per compile on the 9950X3D, depending on how many files the compile reads and how large the project's own are. Waiting for the clock adds up to two of its steps, 3.5 to 6 ms on average on a kernel with 300 Hz. In seven KDE packages, all 326 compiles with a PCH read the same files as without one, apart from those in the PCH.

**`distcc` and `icecream`** could run a compile with a PCH on another computer, which doesn't have it ([hemod#39](https://github.com/implicitF/hemod/issues/39)). So a package gets no PCH if one of them is in `FEATURES` or in front of the compiler in `PATH`, and the build log says so. That was only tested with programs of the same names, because neither is installed here. `CCACHE_PREFIX` is empty for compiles with a PCH, because ccache runs that program even when it is disabled.

**What a record still doesn't cover:** a system header that changes between the planner's check and the compile, because another package is installed in that moment. Within one `emerge`, Portage waits with that by default (`merge-wait` in `FEATURES`), and `hemod` relies on it. Two `emerge` commands at the same time aren't covered.

**Rare cases that remain:**
* **A linked directory and `..`:** if `compat` is a link to a directory, `compat/../x.h` isn't the `x.h` next to `compat`. Ninja shortens the name as if it were, so the record names the wrong file. `hemocc++` sees Clang's full name, and never keeps a PCH's object for such a compile. A package that has one can't get a record.
* **A header that is deleted while a compile reads it:** `hemocc++` can't check it any more, and compiling again fails because it is gone. Clang alone may have got through. That takes a package whose build steps are in the wrong order.
* **A whole directory, or a link, that is swapped while a compile reads from it** isn't noticed, because the files in it keep their change times.

### Records from Another Computer
A comparison builds the package at least twice, which is slow on the computers that `hemod` is for. **Decision (2026-12-30): a slow computer never makes its own records.** They come from a fast computer that compares the package in an exact copy of the slow one's system, or ready-made with a fixed set of packages. The first way is described here. The second doesn't exist yet.

**When it is worth it:** only if the slow computer has to compile the package itself. A comparison builds exactly that version twice. In the same copy, the fast computer could make a binary package of it instead. Installing that takes seconds, where `hemod` still needs about half the time of a normal build or more. So whoever has a fast computer at hand is better off with binary packages.

**What it takes:**
1. **An explicit processor on the slow computer**, such as `-march=skylake`. `-march=native` means another processor on each computer, and gives other flags. `record.sh` refuses it.
2. **An exact copy of its system** on the fast one: programs, libraries and headers, `/etc/portage`, `/etc/clang`, the list of installed packages and the package repositories, but no home directories, keys or network settings. `tests/target/copy.sh HOST ROOT` makes it over ssh, and brings it up to date later. It reads as a normal user there, so it can't copy a file that only root may read. The same package versions and USE flags aren't enough, because the record has checksums of Clang and of every header. Two computers that compiled their own Clang can't be expected to match.
3. **The comparison inside that copy:** `tests/target/record.sh ROOT OUT CATEGORY/PACKAGE-VERSION` starts `tests/compare-package.sh --record` in it with bubblewrap, as a normal user, without network, and with the copy read-only. The fast computer's own packages and `/etc/portage` play no part.
4. **The records**, copied to `/etc/portage/hemod.verified` on the slow computer, which has the same version of `hemod`. Its planner checks them like its own. If anything differs, the package builds with Clang alone.
5. **After each update** of the slow computer, `copy.sh` again. Then `VERIFIED=RECORDS tests/renew-records.sh --root COPY` finds that computer's stale records and makes them again, with `--check` only the first. Each computer needs its own copy and its own records.

**What was tried:** a system made from Gentoo's own stage 3 and binary packages with `-march=skylake`, which shares nothing with the 9950X3D's (`tests/target/build.sh`). The 9950X3D made records for `box2d` and `kwidgetsaddons` in it. A virtual machine on the same computer, with Skylake as its processor model, 4 threads and 8 GB, then built both, with and without `hemod` (`tests/target.sh`). That was before records got their present format, and it hasn't been repeated since. All 14 checks passed: both records were accepted, as many compiles used a PCH as recorded, and the installed files were identical. A changed system header and `-march=native` were both refused, with the reason in the build log.

**On a real laptop** (2026-12-30): the T480 has its own Gentoo with a KDE desktop, 1,230 packages, and versions of glibc and Clang's build that the 9950X3D no longer has. It builds with `-march=native`, so `MARCH=skylake` changed that for this test, on both computers and only in a scratch copy of Portage's settings. Nothing was installed there.

| | 9950X3D: making the record | T480: accepted | T480: Clang | T480: with `hemod` |
|---|---|---|---|---|
| `kwidgetsaddons` 6.32.0 | 68 s | yes, 85 compiles with a PCH | 146 s | 68 s |
| `solid` 6.32.0 | 73 s | yes, 84 compiles with a PCH | 149 s | 81 s |

* The times on the T480 are one build each, with all phases from configure to install.
* On the T480, `tests/compare-package.sh --use RECORD` built each package with and without `hemod`. Every file was identical, and no function called anything else.
* Copying the system took about a minute over a 1 Gbit/s network, 6.6 GB in all, and 8 seconds when little had changed.
* Making a record on the T480 itself takes over 6 minutes for `kwidgetsaddons`.

**Installed there** (the same day): `emerge` then built and installed both packages on the T480 with these records, as root, with `userpriv`, the sandboxes and ccache on, and with `mold` as the linker. 85 and 84 compiles used a PCH, as recorded. It took 70 s and 88 s with everything that `emerge` does. None of the 174 programs and libraries there that use one of the two misses a symbol that it had before, and nothing stayed in `/dev/shm`.
* `make.conf` still has `-march=native` for everything else. A second file in `package.env` sets `CFLAGS` and `CXXFLAGS` with `-march=skylake` for these two packages only.
* With `getbinpkg` in `FEATURES`, as there, `emerge` prefers a binary package of the same version, also an old one built without `hemod`. `--usepkg=n --getbinpkg=n` builds from source.

**What is missing:**
* Ready-made records for a fixed set of packages. If every computer installs the same binary packages of Clang, GCC, glibc, Qt and so on, one record fits all of them. That could suit a distribution that compiles only some packages itself.
* Objects from the two computers must not be compared with each other. Clang calculates constants such as `sin(1.0)` with the C library of the computer it runs on, so they can differ without any PCH. Both builds of a comparison run on the same computer, which is all it needs.

### Settings


* **Clang for both languages:** enabling it switches the package from GCC to Clang, for C as well as C++. `hemod.conf` sets `CC="hemocc"` and `CXX="hemocc++"` together, because Gentoo's build scripts look only at `CC` to decide which compiler is in use ([hemod#17](https://github.com/implicitF/hemod/issues/17)).
* **CMake's module scanning** adds an `@file` to every compile of some C++20 projects, and then nothing gets a PCH. `MYCMAKEARGS="-DCMAKE_CXX_SCAN_FOR_MODULES=OFF"` in the package's settings turns it off. With it, `poppler`'s 207 objects stayed the same, but only 7 of them passed the other rules ([hemod#20](https://github.com/implicitF/hemod/issues/20)).
* **Exact versions only:** enable `=category/package-version`, not the package in general. A new version needs a new comparison.
* **ccache** never sees compiles that use a PCH ([hemod#19](https://github.com/implicitF/hemod/issues/19)). It could only cache them if it were told to ignore differences that matter here. So if you often build the same version again with ccache, Clang alone can be faster than `hemod`. ccache has to sit behind the wrapper, as Portage sets it up. Called as `ccache hemocc++`, it identifies the compiler by the wrapper's file and returned objects from the previous Clang after a version change.

**Gentoo turns PCH off on purpose** in its `cmake`, `ecm` and `meson` eclasses. The `meson` one cites "consistent bugginess" in GCC's PCH support. `hemod` uses Clang's, but this is still a choice against the distribution's default, and problems in packages built this way shouldn't be reported to Gentoo ([#2](https://github.com/implicitF/oxide-suite/issues/2)).

Which packages gain from it, and which must be left alone, is in [PACKAGES.md](PACKAGES.md).

---

## 4. Development Roadmap

### Milestone 0: Is a PCH Worth It? (done 2026-12-29)
**Question:** does a hand-made PCH make a real package build faster, Clang against Clang, without changing the result?

**Answer:** yes for `kde-frameworks/kwidgetsaddons` 6.32.0. The compile takes about half the time, and the output is byte-identical.

Setup: Ryzen 9 9950X3D, 32 jobs, Clang 23.1.6, `-O2 -march=znver5`, ccache off, build directory in RAM. 92 C++ compiles, all with the same flags. 89 used the PCH and 3 generated files didn't. Medians of 3 runs:

| Build | PCH build | Compile | Total | Speedup |
|---|---|---|---|---|
| Ninja, no PCH | – | 11.05 s | 11.05 s | – |
| Ninja, PCH built first | 1.78 s | 4.64 s | 6.42 s | 1.72x (42% less time) |
| Ninja, PCH as a step in the build graph | included | included | 5.25 s | **2.10x (52% less time)** |
| `ebuild compile`, no PCH | – | – | 11.40 s | – |
| `ebuild compile`, PCH in the build graph | included | included | 5.56 s | **2.05x (51% less time)** |

**With today's safety rules it's a little slower.** The table used 51 shared headers, 31 of which pull in `QDebug`, and safety rule 4 now leaves those out. One round with the remaining 20 headers gave 1.60x with the PCH built first (11.13 s to 6.95 s) and 2.03x with it in the build graph (5.48 s), again with identical output.

* **Compile time alone** is 2.38x faster with the PCH ready (11.05 s to 4.64 s).
* **CPU time** falls from 284 s to 88 s.
* **Memory:** the PCH takes 43.8 MB in `/dev/shm`. Peak RAM use was lower with it (about 2.1 GB against 3.3 GB).
* **Output:** all 92 objects and the library were byte-identical in every run.
* **Where the time goes:** without a PCH, Clang spent about 93% of its time reading and checking code, and 7% optimizing (from an earlier traced run, not in the raw results). That's why this package gains so much, and why others may gain less.
* **Not measured:** GCC, which builds this package today. All figures compare Clang with Clang.

What it changed in this plan:
* The PCH holds an umbrella of common system headers, not a shared run of includes. No two files in this package start with the same include ([hemod#1](https://github.com/implicitF/hemod/issues/1)).
* Generated files must not use the PCH. With it, one of them silently gained a function ([#1](https://github.com/implicitF/oxide-suite/issues/1)).
* All of this gain came without a daemon, so the daemon was dropped ([hemod#9](https://github.com/implicitF/hemod/issues/9)).

To repeat it: [`bench/m0/bench.py`](../bench/m0/bench.py). Raw results are next to it. The script got safety fixes after those results were recorded; one more round with the current version gave the same picture (1.72x and 2.16x with Ninja).

**Go for Milestone 1.** Even with the PCH finished before the compile starts, which is how the new design works, and with today's safety rules, the gain is about 1.6x, above the 1.5x target. Building it alongside the compile would bring that to about 2x ([hemod#13](https://github.com/implicitF/hemod/issues/13)). This is one package that suits the idea well, so Milestone 4 has to show it holds for others.

---

### Milestone 1: Stateless Wrapper in Passthrough Mode (done 2026-12-29)
**Goal:** put `hemocc++` in the place of `CXX` inside Portage's sandbox without changing any build.

* **Tasks:**
  1. Write `shim-c/src/main.c` as `hemocc` and `hemocc++`. With no index, it runs the real compiler with `execve` and unchanged arguments.
  2. Take the real compiler's path from configuration, for example `HEMOD_REAL_CC` and `HEMOD_REAL_CXX`. Stop with a clear message during configure if it is missing, and keep ccache working ([hemod#8](https://github.com/implicitF/hemod/issues/8)).
  3. Write `portage/bashrc` with the directory setup, the cleanup, the die hook and the removal of leftovers. It doesn't call a planner yet. Test the cleanup with a direct `die`, a failed `emake`, a killed phase, a killed `emerge`, and two builds at once.
  4. Write `portage/env/hemod.conf`, which sets `CC="hemocc"` and `CXX="hemocc++"` for chosen packages.
  5. Test with a clean build of `kde-frameworks/kwidgetsaddons` and of `dev-build/cmake`.
* **Exit Criteria:** both packages build with output identical to a build without the wrapper, each call costs less than 1 ms extra, and nothing stays in `/dev/shm` after a normal, failed or killed build once the next build has started.
* **Result:** all met, with each call costing about 0.13 ms. `kwidgetsaddons` 6.32.0 (92 objects, 278 installed files) and `cmake` 4.3.6 (503 objects, 4057 installed files) came out byte-identical. Tests: `tests/shim.sh` for the wrapper and the key, `tests/portage.sh` and `tests/portage-root.sh` for the hooks, and `tests/compare-package.sh` for whole packages.
* **How root was tested:** `emerge` ran as root with `userpriv` and Portage's sandboxes on, but only inside a private user namespace with no rights on the real system. That covers failed builds, Ctrl-C, and `emerge` and all its processes killed at once.
* **Not tested yet:** a real installed system, a full `/dev/shm`, and other versions of Portage or Clang. The first two are for the VM in Milestone 4.

---

### Milestone 2: `hemod-plan` in Blood 0.0.26 (done 2026-12-30)
**Goal:** a planner that does automatically what Milestone 0 did by hand, and that can't break a build.

* **What was built:**
  1. **Read and group (`graph.blood`):** reads `ninja -t compdb` for every build directory, and groups compiles by the key from `hemod-key`. A package without Ninja, such as `cmake` itself, gets no PCH.
  2. **Scan (`scan.blood`, `project.blood`):** finds the directives that matter with `std.simd.u8x32`, in each source and in every project header it includes, and applies the rules in section 5.
  3. **Select (`headers.blood`):** takes the system headers that at least 3 sources of a group always include, minus the ones the rules leave out. A group needs at least 3 sources.
  4. **Build and index (`main.blood`, `index.blood`):** writes the umbrella headers to `${T}`, builds the PCHs in `/dev/shm`, tests each with an almost empty source, and writes the index last.
  5. **Wrapper:** `hemocc++` waits for the planner, looks up its key and source in the index, adds the PCH, and repeats a failed compile without it.
* **Changed on the way:** the planner runs *next to* the first build steps, which was planned as a decision for later ([hemod#13](https://github.com/implicitF/hemod/issues/13)). Finished before the build, it reached 1.39x on `kwidgetsaddons`, below the 1.5x target.
* **Exit Criteria:** all tests pass in `blood test`, `src_install` recompiles nothing, and `kwidgetsaddons` compiles at least 1.5x faster with no differences in stripped objects.
* **Result:** all met. Whole `src_compile` phase with everything `hemod` adds, median of 5 rounds with 32 jobs, one build at a time, Clang against Clang ([`bench/m2/bench.sh`](../bench/m2/bench.sh)):

| Package | Compiles with a PCH | Clang | With `hemod` | Speedup |
|---|---|---|---|---|
| `kwidgetsaddons` 6.32.0 | 85 of 92 | 11.41 s | 6.88 s | **1.66x** |
| `solid` 6.32.0 | 84 of 104 | 13.25 s | 8.97 s | **1.48x** |

  This was measured with a mistake: the builds with Clang alone also ran `hemod`'s hooks and the first part of the planner. Milestone 4 has corrected numbers.

* **Output:** 8 packages that got a PCH were compared, with the same fixed build date (`SOURCE_DATE_EPOCH`) for both builds. In 7, every object and installed file was byte-identical without stripping anything, no function called anything else, and nothing was compiled again while installing. The eighth is `taglib`, see below. `exiv2` and `glibmm` came out identical too, but got no PCH.

| Package | Compiles with a PCH |
|---|---|
| `kwidgetsaddons`, `solid` | 85 of 92, 84 of 104 |
| `kcoreaddons`, `kconfig` | 40 of 60, 25 of 49 |
| `kcodecs`, `karchive` | 11 of 35, 7 of 18 |
| `abseil-cpp`, `taglib` (32 and 64 bit) | 18 of 312, 52 of 296 |
| `exiv2`, `glibmm` | none |

* **Where it doesn't help:** a package has to share many headers between files and keep macros out of the way. `exiv2`, `glibmm` and a 32 and 64 bit build of `harfbuzz` got no PCH at all, and `poppler` got one for 7 of 334 compiles.
* **Tests:** the Blood tests in `planner-blood` replace Clang and the disk, and make every write, rename and read fail in turn, with a full disk at every size. `tests/plan.sh` runs the real programs on small projects.
* **Review:** two rounds of review found 14 problems, nearly all of them ways to get a different object. All are fixed and have a test, except that a source's own function can still lose to a library function of the same name (rule 4).
* **Several build directories:** two packages that build for 32 and 64 bit with CMake and Ninja got PCHs for both:

| Package | Compiles with a PCH | PCHs | Result |
|---|---|---|---|
| `abseil-cpp` 20260107.1 | 18 of 312 | 2 for each ABI | same files, same calls |
| `taglib` 2.3.2-r1 | 52 of 296 | 1 for each ABI | **one function calls something else**, in both ABIs (rule 4) |

`taglib` therefore must not be enabled. Its result doesn't come from the two build directories: each ABI has its own keys and PCHs, and the same source changes in both.
* **Not tested yet:** a real installed system, a hardened profile, other versions of Clang, and large packages such as LLVM.

---

### Milestone 3: Strict Records and ccache (done 2026-12-30)
**Goal:** a package only gets precompiled headers while everything is as it was when they were compared, and ccache can't get in the way.

* **What was built:**
  1. **Records (`record.blood`):** the planner writes a lock from the compared build, and checks it before every other build. See "Records" in section 3 ([hemod#18](https://github.com/implicitF/hemod/issues/18)).
  2. **Hook:** a missing or stale record means Clang alone, with a warning. There is no setting to skip the check.
  3. **ccache:** off for compiles with a PCH, unchanged for all others ([hemod#19](https://github.com/implicitF/hemod/issues/19)).
  4. **`tests/compare-package.sh`** writes the record before its second build, so every comparison also tests the check.
* **Decided against:** more rules in the planner for functions that call something else because of a PCH, as in `taglib` ([#1](https://github.com/implicitF/oxide-suite/issues/1)). They would be guesses. The comparison finds the real cases, and the record makes sure that its result still holds.
* **Exit Criteria:** any drift ends in a normal build with the same objects as Clang alone, a record is accepted in another directory and with other jobs, all earlier tests pass, and the eight packages are compared again.
* **Result:** all met. The same seven packages are byte-identical, with no function calling anything else: `kwidgetsaddons`, `solid`, `kcoreaddons`, `kconfig`, `kcodecs`, `karchive`, and `abseil-cpp` for 32 and 64 bit. `taglib` still changes and gets no record. For each of them, a build configured at another time accepts the record. Median of 5 rounds with [`bench/m2/bench.sh`](../bench/m2/bench.sh), including the check:

| Package | Clang | With `hemod` | Speedup |
|---|---|---|---|
| `kwidgetsaddons` 6.32.0 | 10.98 s | 6.81 s | **1.61x** |
| `solid` 6.32.0 | 12.93 s | 8.83 s | **1.46x** |

  With `hemod`, both take as long as in Milestone 2, or slightly less. Clang alone was faster this time.

  This was measured with a mistake: the builds with Clang alone also ran `hemod`'s hooks and the first part of the planner. Milestone 4 has corrected numbers.
* **Tests:** `tests/plan.sh` changes one thing at a time in a small project, from a patched source to another build of Clang. Each time there must be no PCH, a reason, and the same objects as with Clang alone. `tests/portage.sh` and `tests/portage-root.sh` do the same through `ebuild` and `emerge`.
* **Review:** it found that the first version could miss headers that only a compile reads (`zlib.h` in `karchive`) in packages that use CMake's `moc` support, because CMake's own steps name the same sources in Ninja's log. It also found that `-flto` could be added unnoticed. Both are fixed and have tests, and a separate script confirmed for two packages that the record has every file from Ninja's log except those the build makes.
* **Not tested yet:** a real installed system, and a record made on one machine and used on another of the same kind.

---

### Milestone 4: Many Packages (done 2026-12-30)
**Goal:** find out where `hemod` helps, where it doesn't, and whether it ever changes a program.

* **What was done**, with the scripts in [`bench/m4`](../bench/m4) and the raw results next to them:
  1. **Survey (`survey.sh`):** all 274 installed packages with C++ code that build with CMake or Meson were configured and planned. 271 have a plan. `cmake` and `numpy` don't use Ninja, and the newest Clang didn't configure in the scratch directory.
  2. **Comparison (`compare-all.sh`):** every package that would get a PCH was built with and without it, except `hugin`, which doesn't build with Clang.
  3. **Benchmarks (`bench.sh`):** compile and install phases together, one build at a time, on an otherwise idle desktop.
  4. **Virtual machine (`tests/vm.sh`):** a Gentoo system with `hemod` installed and enabled the way the README says.
* **Exit Criteria:** a tested list of packages that build faster with no differences in stripped objects, and a list of packages to leave alone.
* **Result:** both lists are in [PACKAGES.md](PACKAGES.md). Of 135 packages, 121 are byte-identical with nothing stripped, and no function calls anything else. 14 are to be left alone, `taglib` among them. 16 of the 51 identical ones that were timed build at least 5% faster.

**How far it reaches:** 5,217 of 45,889 compiles (11%) can use a PCH, in 135 of 271 packages. Nearly all of the packages that gain are KDE's. LLVM, Clang, OpenCV, Mesa, `spirv-tools`, `poppler` and `qtbase` get none. The most common reasons:

| Compiles | Packages | Reason |
|---|---|---|
| 10,609 | 98 | include a file that the build makes, such as TableGen's in LLVM ([#7](https://github.com/implicitF/oxide-suite/issues/7)) |
| 8,737 | 41 | a project header has a pragma that can change code |
| 5,025 | 188 | fewer than 3 similar compiles |
| 4,191 | 168 | generated sources, such as `moc` output |
| 1,973 | 52 | a project header sets a macro that the PCH's headers use |
| 1,813 | 81 | set a macro before their last system include |

Relaxing the first two was tried and gains almost nothing, because most of those sources then fail another rule. A few packages get no PCH only because of an option that the key doesn't know ([#9](https://github.com/implicitF/oxide-suite/issues/9)). Three of those options are accepted since then: `-fno-cxx-modules`, `-fno-check-new` and `-fno-cxx-exceptions`. They only turn something off, and the PCH is built with them too. Only `qca` 2.3.12 gains from it, with a PCH for 19 of its 52 compiles, and comes out identical. `highway` and `gamescope` then fail other rules and still get none. `-include`, `-Xclang` and `-x` can do anything, so they stay refused.

**Where it pays off:** on this processor, only in packages where many compiles share a PCH. At 32 jobs, all ten identical packages with 80 or more of them are faster, by 1.36x in the middle, from 1.04x to 1.66x. With 40 to 79 it is about even, and with fewer most get slower, down to 0.65x for `kcodecs`. Planning and building the PCHs usually takes one to three seconds, up to ten in `digikam`, and compiles that could use one wait for it. The allowlist therefore matters for speed too: only enable what was measured. A rule in the planner that skips small packages could help ([#6](https://github.com/implicitF/oxide-suite/issues/6)).

**The cases from [hemod#10](https://github.com/implicitF/hemod/issues/10)**, median of 2 to 5 rounds:

| Case | Package | Clang | With `hemod` | Speedup | For comparison |
|---|---|---|---|---|---|
| Suits it well | `kwidgetsaddons` | 12.0 s | 7.4 s | **1.62x** | GCC 13.4 s |
| | `solid` | 14.0 s | 9.8 s | **1.42x** | GCC 16.3 s |
| 8 jobs instead of 32 | `kwidgetsaddons` | 21.8 s | 11.2 s | **1.95x** | 1.62x with 32 jobs |
| | `solid` | 23.4 s | 13.7 s | **1.71x** | 1.42x with 32 jobs |
| | `kcoreaddons` | 12.7 s | 10.3 s | 1.23x | 0.97x with 32 jobs |
| | `kpeople` | 9.7 s | 7.3 s | 1.34x | 1.06x with 32 jobs |
| | `kconfig` | 12.6 s | 11.6 s | 1.09x | 0.94x with 32 jobs |
| | `kcodecs` | 4.3 s | 4.6 s | 0.95x | 0.65x with 32 jobs |
| | `karchive` | 4.3 s | 5.0 s | 0.87x | 0.72x with 32 jobs |
| Many flag groups | `kio` (fails the comparison) | 36.2 s | 33.2 s | 1.09x | GCC 45.7 s |
| | `plasma-workspace`, 21 PCHs | 129.2 s | 124.1 s | 1.04x | |
| Not Qt | `qpdf` | 13.3 s | 11.5 s | 1.16x | GCC 17.0 s |
| The package's own PCH | `ktexteditor` | 21.8 s | 14.8 s | 1.47x | its own: 12.8 s |
| | `kcoreaddons` | 7.8 s | 8.0 s | 0.97x | its own: 6.8 s |

* **Fewer jobs gain more, and that is the case `hemod` is for** (see "Target Hardware" in section 1). All seven packages measured with 8 jobs did better than with 32. Five are faster than Clang alone, by 1.09x to 1.95x, where with 32 jobs three were. `karchive` and `kcodecs`, with 7 and 11 compiles, still lose.
* **GCC**, which Gentoo uses by default, took 12 to 27% longer than Clang alone in all six packages where it was measured.
* **A package's own PCH is faster than `hemod`** in both packages that were tried, because it is a step in the build graph and also covers generated sources and `QDebug`, which `hemod` leaves out to keep the program the same (rule 4). Those builds weren't compared for differences, and Gentoo turns such PCHs off on purpose ([#2](https://github.com/implicitF/oxide-suite/issues/2)).
* **LLVM** was meant to be the case with heavy optimization, but gets no PCH at all. A package without one can't have a record, so `hemod` costs it nothing.
* **The numbers of Milestones 2 and 3 were slightly too good.** Their builds with "Clang alone" also ran `hemod`'s hooks and the first part of the planner, because the benchmark left its earlier line in `package.env`. The table above replaces them. It also counts the install phase, which they didn't, so the times can't be compared directly.

**What the comparison found:** of the packages it refused, `gwenview`, `kio`, `digikam` and `taglib` install a library that differs. All four are cases of rule 4: a source sees a declaration that it didn't include. In the first three it is a class that the source only declares, such as `class QUrl;`, about which Qt then stores more. No rule in the planner would have caught them, so comparing each package stays necessary ([#1](https://github.com/implicitF/oxide-suite/issues/1)). One case was a mistake in the planner and is fixed: `baloo` got Qt's version tag from the PCH, because three sources only include `<QtTypes>` ([hemod#30](https://github.com/implicitF/hemod/issues/30)).

**In the virtual machine**, all 36 checks pass: three packages at once with records made there, `/dev/shm` with too little room and completely full, builds stopped with SIGTERM and SIGKILL, a changed system header, and `hemod` removed while it was enabled. The installed files were the same each time. A record from another system was refused, as intended.

**One failure without an explanation:** in one of about 80 runs of `tests/portage-root.sh`, the cleanup left its directories in `/dev/shm`. The next build with `hemod` removes such a directory ([#8](https://github.com/implicitF/oxide-suite/issues/8)).

**Not tested yet:** a hardened profile, other versions of Clang, a real installed system over a longer time, and packages that this system doesn't have.

---

### Milestone 5: Target Hardware and Rust Port
**Goal:** a planner for daily use on the target hardware. Blood's README calls the language early pre-alpha, and on a slow processor with little memory, what the planner needs matters more.

**With few cores** ([hemod#31](https://github.com/implicitF/hemod/issues/31), 2026-12-30). Compile and install phases together, Clang alone and with `hemod`, with one job per thread. The 9950X3D had 8 GB of memory, the T480 32:

| Package | T480, 4 cores, 8 threads | | 9950X3D, 4 cores, 8 threads | | 9950X3D, 2 cores, 4 threads | | 8 jobs, all cores | 32 jobs |
|---|---|---|---|---|---|---|---|---|
| `kwidgetsaddons` | 139.0 s, 61.2 s | **2.27x** | 34.2 s, 16.9 s | **2.02x** | 62.6 s, 28.8 s | **2.17x** | 1.95x | 1.62x |
| `solid` | 145.9 s, 73.3 s | **1.99x** | 35.8 s, 20.2 s | **1.77x** | 64.9 s, 34.5 s | **1.88x** | 1.71x | 1.42x |
| `kcoreaddons` | 78.7 s, 52.6 s | **1.49x** | 19.3 s, 14.1 s | **1.38x** | 35.1 s, 23.0 s | **1.53x** | 1.23x | 0.97x |
| `baloo` | 162.4 s, 112.1 s | **1.45x** | 39.2 s, 28.4 s | **1.38x** | 72.8 s, 53.0 s | **1.37x** | | 1.09x |
| `kconfig` | 63.5 s, 49.6 s | **1.28x** | 17.1 s, 14.2 s | **1.21x** | 27.4 s, 21.2 s | **1.29x** | 1.09x | 0.94x |
| `kcodecs` | 25.5 s, 21.0 s | **1.21x** | 6.3 s, 5.8 s | **1.09x** | 11.3 s, 8.7 s | **1.29x** | 0.95x | 0.65x |
| `karchive` | 23.3 s, 21.7 s | **1.07x** | 6.0 s, 6.0 s | 0.99x | 10.2 s, 9.2 s | **1.11x** | 0.87x | 0.72x |
| `kdeplasma-addons` | | | | | 192 s, 185 s | 1.04x | | 1.01x |
| `plasma-workspace` | | | 431 s, 414 s | 1.04x | 872 s, 814 s | 1.07x | | 1.04x |

The first seven are medians of two rounds, which differ by at most 2%, and by 5% for `karchive` on the 9950X3D. `kdeplasma-addons` was built once. So was `plasma-workspace` with 4 cores, and twice with 2, where Clang alone took 843 s and 901 s. Its builds had no warm-up round, and Clang alone always came first, which may favour `hemod` a little. So its gain is hardly more than the difference between two builds.

* **The T480** has an i7-8650U with 8 MB of L3 cache, Gentoo, and the same versions of Clang and of the packages, built with `-march=native`. It was plugged in and otherwise idle. It isn't a stock one: it has the cooler with two heat pipes from the model with an NVIDIA chip, without that chip in use, and a PTM7950 thermal pad. It didn't get hotter than 79 °C. A stock one may slow down when it is hot, and wasn't measured.
* **Sharing cores helps `hemod`.** Every package that was also measured with `-j8` on all cores does better with 8 threads on 4 cores. The compiles get slower, and the PCH saves a part of each.
* **Small packages lose little or nothing** ([#6](https://github.com/implicitF/oxide-suite/issues/6)): the smallest one measured, with 7 compiles that use a PCH, breaks even with 4 cores of the 9950X3D, and wins with 2 and on the T480. Packages with 4 to 6 weren't measured, and may lose a little.
* **Memory was never short.** On the 9950X3D, where it was measured, no build used more than 3.4 GB, PCHs included, or had to wait for memory, not even `kate-addons` with 4 threads and only 4 GB. In small packages `hemod` often needs less than Clang alone, because each compile does.
* **The comparison pays off after the fifth build at best:** on the T480, `tests/compare-package.sh` took 6:21 minutes for `kwidgetsaddons`, and each later build of the same version saves 78 s. No other package measured saves more, and `karchive` saves 1.5 s, so it never makes up for its comparison in practice. All these builds have to happen before an update of Clang, GCC, glibc or Qt makes the record stale. So for a package that is built once or twice per version, a record made on the same computer costs more than it saves. Besides the two builds, it configures three times and compiles each source with a PCH twice more to compare the calls. All of its 15 checks passed there, and every object and installed file was the same.

**How it was limited:** `bench/m5/limited.sh`, with a systemd scope for memory (and at most 2 GB of swap) and `taskset` for the cores, because without root rights systemd ignores `AllowedCPUs` here. Two more things are different from `systemd-run --scope -p AllowedCPUs=0-3 -p MemoryMax=8G`:
* On the 9950X3D, processors 0 to 3 are four cores with one thread each. The second threads are 16 to 31. So the tests ran on 8 to 11 with 24 to 27, which are 4 cores with both threads, or half of them. They belong to the half of the processor with the smaller L3 cache, 32 MB instead of 96.
* A limit on a control group doesn't show in `/proc/meminfo`, where the planner looks. So the tests put the limit there as well. In a container with less memory than its host, the planner allows itself too much. With one PCH per job that hardly matters, but with more it would ([#10](https://github.com/implicitF/oxide-suite/issues/10)).

Neither the cache nor the speed of the cores can be reduced this way. The T480 shows what that means: it needs about four times as long, and `hemod` helps it more.

**The planner and Clang, measured apart.** The planner ran alone after the configure phase, median of three runs. On the 9950X3D it didn't check a record, which costs little there. On the T480 it did, and that takes longer (see below):

| Package | PCHs | Whole run | Before, building and testing the PCHs | The planner itself | Clang | Largest Clang |
|---|---|---|---|---|---|---|
| **4 cores, 8 threads** | | | | | | |
| `kwidgetsaddons`, 92 compiles | 1 | 1.6 s | 0.2, 1.3 and 0.2 s | 0.04 s, 8 MB | 1.7 s | 313 MB |
| `kconfig`, 49 compiles | 3 | 1.8 s | 0.3, 1.4 and 0.2 s | 0.12 s, 9 MB | 5.3 s | 297 MB |
| `baloo`, 146 compiles | 6 | 2.7 s | 0.5, 1.9 and 0.3 s | 0.23 s, 13 MB | 12.6 s | 303 MB |
| `kdeplasma-addons`, 360 compiles | 6 | 2.8 s | 0.6, 1.9 and 0.3 s | 0.31 s, 23 MB | 13.3 s | 296 MB |
| `plasma-workspace`, 1,190 compiles | 8 | 4.0 s | 0.9, 2.4 and 0.6 s | 0.49 s, 125 MB | 23.6 s | 322 MB |
| `digikam`, 2,361 compiles | 6 | 7.2 s | 3.9, 2.9 and 0.4 s | 2.35 s, 400 MB | 21.8 s | 435 MB |
| **2 cores, 4 threads** | | | | | | |
| `kwidgetsaddons` | 1 | 1.7 s | 0.2, 1.3 and 0.2 s | 0.04 s, 8 MB | 1.7 s | 313 MB |
| `kconfig` | 3 | 2.5 s | 0.4, 1.9 and 0.2 s | 0.12 s, 9 MB | 6.5 s | 297 MB |
| `baloo` | 4 | 3.0 s | 0.5, 2.1 and 0.4 s | 0.17 s, 11 MB | 10.6 s | 299 MB |
| `kdeplasma-addons` | 4 | 2.9 s | 0.5, 2.1 and 0.3 s | 0.17 s, 19 MB | 10.1 s | 295 MB |
| `plasma-workspace` | 4 | 3.8 s | 0.8, 2.3 and 0.7 s | 0.32 s, 126 MB | 12.8 s | 321 MB |
| `digikam` | 4 | 7.4 s | 3.8, 3.1 and 0.5 s | 2.22 s, 400 MB | 15.7 s | 435 MB |
| **T480, 4 cores, 8 threads** | | | | | | |
| `kwidgetsaddons` | 1 | 4.9 s | 0.8, 3.7 and 0.4 s | 0.22 s, 8 MB | 4.8 s | 312 MB |
| `kconfig` | 3 | 6.7 s | 1.3, 4.8 and 0.7 s | 0.55 s, 9 MB | 19.0 s | 300 MB |
| `baloo` | 6 | 10.5 s | 2.2, 7.2 and 1.1 s | 1.03 s, 14 MB | 48.5 s | 306 MB |

Seconds of the planner and of Clang are processor time. Next to the build, the planner takes longer, because the compiles want the same cores: 4.9 s for `kwidgetsaddons` with 8 threads, 7.4 s with 4, and 12.1 s on the T480.

**Where the Rust port pays off:**
* **In what it needs to run.** That is the main reason: a compiler that Gentoo has as a package, no language that calls itself early pre-alpha, and no AVX2. The T440p and T480 have AVX2, and Blood can already build a planner without it (section 1), so for them it is about the first two.
* **Hardly in time.** Without a record to check, Clang takes 96 to 98% of the processor time on the 9950X3D, about three quarters of it to build the PCHs. With one, as in every real build, it takes 84 to 96% on the T480, where checksums are most of the rest. If the planner itself took no time at all, `kwidgetsaddons` would save 0.22 of 61.2 s there. The port doesn't make comparisons cheaper either.
* **Not in the checksums.** A record has those of Clang's own programs, 242 MB together. The T480's processor has no instructions for SHA-256 and takes 0.5 s for them, where the 9950X3D takes 0.1 s. `sha256sum` does that next to the search for headers, so another checksum would save less than that, and would need a new format.
* **In very large packages,** but so far that is only `digikam`, which fails the comparison and may not use `hemod`. There the planner itself takes a third of the whole run and 400 MB, as much as the largest Clang, and Clang's part is 83 to 87%. In `plasma-workspace`, the largest package that may use it, 125 MB is no problem with 8 GB.
* **More speed has to come from elsewhere:** from smaller PCHs, or from more of them where a package has many groups of files.

**More PCHs than jobs: no clear gain.** The planner builds at most one PCH per job. The option `--pchs` sets another number, and the limit by memory still applies:

| Package | Limits | PCHs | Compiles with a PCH | Compared with Clang alone |
|---|---|---|---|---|
| `baloo` | 4 threads, 8 GB | 4 (one per job), 6 | 63, 74 of 146 | 1.37x, 1.43x |
| `kdeplasma-addons` | 4 threads, 8 GB | 4 (one per job), 6 | 30, 40 of 360 | 1.04x, 1.05x |
| `plasma-workspace` | 4 threads, 8 GB | 4 (one per job), 14 | 66, 157 of 1,190 | 1.04x, 1.02x |
| | again, with 14 before 4 | 4 (one per job), 14 | 66, 157 | 1.10x, 1.14x |
| | 8 threads, 8 GB | 7 (at most one per job), 21 | 108, 186 | 1.04x, 1.06x |
| `kate-addons`, may not use `hemod` | 4 threads, 8 GB | 4 (one per job), 8, 14 | 104, 137, 167 of 287 | 1.29x, 1.38x, 1.46x |
| | 4 threads, 4 GB | 4 (one per job), 14 | 104, 167 | 1.30x, 1.46x |
| | 8 threads, 8 GB | 8 (one per job), 14 | 137, 167 | 1.36x, 1.43x |

* **Memory isn't what limits it.** Even with 4 GB, no build had to wait for memory.
* **`kate-addons` gains clearly,** also with 4 threads without a warm-up round, but its files don't come out the same, so it may not use `hemod` (see [PACKAGES.md](PACKAGES.md)).
* **Of the packages that may, only four ever get more than 4 PCHs:** `plasma-workspace` 21, `kwin` 7, `kdeplasma-addons` and `baloo` 6. `baloo` gains 4%. In `plasma-workspace` the result depends on the order of the builds. More PCHs also make every compile wait longer at the start: with 4 threads, the planner takes 16 s for 14 PCHs, and 6 s for 4.
* **Decision: it stays at one PCH per job.** If more large packages pass the comparison later, the number of files in a group would be a better measure than the number of jobs ([#10](https://github.com/implicitF/oxide-suite/issues/10)).

* **Tasks:**
  1. **Done:** measure on a T480 and with 2 and 4 cores, the planner and Clang apart, and the limit of one PCH per job.
  2. **Done as a design, tried with two packages:** records that a fast computer makes for a slow one (see "Records from Another Computer" in section 3).
  3. **Done:** close the gaps in the records ([hemod#35](https://github.com/implicitF/hemod/issues/35) to [hemod#39](https://github.com/implicitF/hemod/issues/39)). Records and the index have a new format for that, which the port should keep.
  4. **Done:** port `hemod-plan`, and the wrapper and `hemod-key` with it, to Rust with the same formats. They also run on x86-64 processors older than Haswell (see "What It Needs to Run" in section 1).
  5. **Done:** run both planners on every Milestone 4 package and compare their indexes.
  6. **Started:** use `hemod` on a real system for a while (see "On a Real System" below), and measure an older laptop, such as a T440p. The versions in C and Blood stay until this is done.
* **Exit Criteria:** results from target hardware (met), both planners give the same index (met), the Rust one needs less time and memory for large packages (met for `digikam`; `plasma-workspace` needs less memory and as much time), and full KDE and LLVM updates complete with it (open, part of task 6).

#### The Rust Port
Everything that gets installed is now in Rust, in `rust/`, without dependencies (2026-12-30). Options, messages, records and the index stayed the same, so records from before still fit. The first versions in C and Blood are only there to compare with.

**The same results:**
* **All tests pass with it,** the same ones as with the first versions: the wrapper (187 checks), the planner on small projects (132), the hooks (140, and 29 as root), the comparison (37, and 25 for changed calls), the allowlist (21), the Gentoo VM (36) and the slower virtual computer with records made here (14). The planner has 67 tests of its own.
* **Real packages:** `bench/m5/parity.sh` configured all 272 packages from Milestone 4 and let both planners make a plan for each. In 269 of them, everything was the same: 45,863 compiles, of which 5,217 get one of 306 PCHs, the umbrella headers, the lists of what is in each PCH, the record and the index. For the 135 packages with a PCH, each planner also accepted the other's record, and then made the same index. The other three couldn't be compared: `clang` 23.1.6-r1 doesn't configure here, and `numpy` and `cmake` have no Ninja files after `src_configure`. Nothing was built, so what each compile reads was made up for these records.
* **Random input:** `tests/parity.py` gives both wrappers the same commands, environments, lists and damaged data, 1,196 comparisons in each run. The parts of the planner that read files were compared too, with 52,173 real headers and over a million made-up or damaged inputs, such as sources, commands, records and Clang's output. That took a changed copy of the Blood planner, which isn't in the repository.

**The differences that are left,** apart from the text of `--help`, only show with damaged input: where the Blood planner crashes on a broken record, the Rust one says so, `hemod-key` prints nothing instead of the answers before the damage, and messages show a replacement character for bytes that aren't text.

**What the planner itself needs,** without Clang, limited to 4 cores with 8 threads as above:

| Package | Planner in Blood | Planner in Rust | Whole run with Clang, Blood and Rust |
|---|---|---|---|
| `kwidgetsaddons`, 92 compiles | 0.04 s, 8 MB | 0.13 s, 13 MB | 1.7 s, 1.8 s |
| `baloo`, 146 compiles | 0.24 s, 13 MB | 0.27 s, 15 MB | 2.8 s, 2.7 s |
| `plasma-workspace`, 1,190 compiles | 0.50 s, 136 MB | 0.49 s, 38 MB | 4.0 s, 3.9 s |
| `digikam`, 2,361 compiles | 2.60 s, 409 MB | 1.88 s, 200 MB | 7.3 s, 6.3 s |

Seconds of the planner are processor time, and all are medians of three runs without a record. In small packages the Rust planner needs a little more, because it reads the sources with several threads. The whole run doesn't take noticeably longer.

The first Rust version needed about twice as long as Blood's for `digikam`, because that package has hundreds of include directories, and the planner made a path for each of them for every include. It now remembers which directory has which name. Equal arguments of all compiles are kept only once, which halves the memory.

**The wrapper** needs about 0.03 ms more for each compile than in C, probably because Rust's programs load one more library when they start.

#### On a Real System
The Rust version is installed on the 9950X3D, a KDE desktop in daily use, since 2026-12-30, for `kwidgetsaddons` 6.32.0 and `solid` 6.32.0. A T480 has it for the same two packages, [with records from the 9950X3D](#records-from-another-computer). The rest of this section is about the 9950X3D. Both were built with GCC before. `emerge` built and installed both at the same time, with `userpriv`, the sandboxes and ccache on.

| | Compiles that could use a PCH | Compiles that did |
|---|---|---|
| `kwidgetsaddons` | 85 of 92 | 85 |
| `solid` | 84 of 104 | 84 |

* **The packages:** both records from the repository still fit. Both libraries are byte for byte those of an earlier build with `hemod` in a scratch directory, and all files of that build were the same as with Clang alone. The lists of installed files are the same as with GCC.
* **The change from GCC to Clang:** each compiler exports some symbols that the other doesn't. None of the 172 programs and libraries there that use one of the two needs a missing one. Dolphin, Kate, Discover, System Settings, the Info Center and a message box start and keep running with them, on a desktop without a screen.
* **Other packages:** `which` has the same files and the same build log with the hooks as without them.
* **Cleanup:** nothing stayed in `/dev/shm`.
* **Found on the way:** when the planner failed, `emerge` didn't say so ([hemod#45](https://github.com/implicitF/hemod/issues/45)).

**The first system update** with the hooks in place, on the same day: 44 packages, among them glibc 2.44, GCC, LLVM 23 and Qt, all built without `hemod`. None failed, and nothing stayed in `/dev/shm`. Afterwards both records were stale. A build in a scratch directory said so, named the new `libLLVM.so` and the changed glibc headers, and used no PCH. New records, made with the new versions, give the same plan and again no differences: 85 of 92 compiles for `kwidgetsaddons`, 84 of 104 for `solid`, and 18 of 312 for `abseil-cpp` in 32 and 64 bit. All tests pass with the updated system too, among them the 36 checks in the virtual machine, whose system was made again from the updated packages.

So a rolling system makes records stale often: here after less than a day. Each time, a package goes back to a normal Clang build until somebody compares it again, which takes longer than two builds. `tests/renew-records.sh` finds the stale records in half a second and makes them again ([hemod#48](https://github.com/implicitF/hemod/issues/48)).

This was one build of two small packages. It wasn't a benchmark, and nobody has used the desktop with them for long. Still open are larger packages, and failed or stopped builds outside the virtual machine.

---

## 5. Safety

### PCH Safety Rules
Tested with Clang 23.1.6. Breaking rules 1 to 5 can change a program with no error message. For most of them, `tests/plan.sh` has a source that really changes, or no longer compiles, if the rule is ignored.
1. **Exact key.** The key is the compile's working directory, then every argument after the compiler's name, in order, except `-c`, `-o`, `-MD`, `-MP`, `-MF`, `-MT`, `-MQ` with their values, and the source file. `-MD` and `-MF` have to be there, because without Clang's list no one could check what the compile read. It also covers the environment variables that change what Clang reads or produces: `CLANG_NO_DEFAULT_CONFIG`, `HOME` (for a user's Clang config file), `SOURCE_DATE_EPOCH` and `HEMOD_REAL_CXX`. The source file is looked up separately. This is defined once, in `shim-c/src/key.c`. The wrapper uses it directly and the planner asks `hemod-key`, so they can't disagree. **Only options on the list in `key.c` are accepted**, and a compile with any other option gets no key. That costs only speed. The first version listed what to refuse instead, and a review found several ways around it, such as `-Wp,-include,FILE` and `--config=FILE`. `CCC_OVERRIDE_OPTIONS` and `@FILE` can add any option, so they are refused too. So are `-frounding-math` and `-ftrapping-math`: even with a PCH built from the same flags, a test program calculated a different number. The working directory matters because Meson uses relative include paths. Clang silently accepts a `-D` present on one side only, different `-I` paths, and missing hardening macros such as `-D_GLIBCXX_ASSERTIONS` ([hemod#3](https://github.com/implicitF/hemod/issues/3)).
2. **No macros before the shared headers.** Loading the PCH first means its headers never see macros the file sets before including them. Skip a file if there is a `#define`, an `#undef` or a pragma that can change code (such as `#pragma pack`) anywhere before its last system include, if it includes a `config*.h` file, or if the command has a forced `-include` of a project file. In a test, a `config.h` that turned on `_GLIBCXX_ASSERTIONS` lost its effect without a warning ([hemod#3](https://github.com/implicitF/hemod/issues/3)). More cases follow from this:
   * **Project headers** can set macros too. The planner reads all of them that a source includes, and skips the source if any file behind the PCH contains the name of a macro one of them sets, even in a comment. Include guards don't count, because Clang sees those names the same way with a PCH.
   * **Files the build makes** have macros nobody knows yet. Skip sources that include one, except `ui_*.h` made from `.ui` files, which only include Qt headers. Also skip sources that need a header that doesn't exist at all.
   * **Includes the planner can't follow**, such as `#include MACRO`, and system includes inside `{ }`.
   * **The other way round:** a source that tests a macro (`#ifdef PATH_MAX`) which only a header in the PCH sets, and not one it includes itself, would take the other branch. The same goes for tests in system headers that the source includes and the PCH doesn't have.
   * **The right file:** when two include directories have a header of the same name, the planner has to look at the one Clang uses, so it searches them in Clang's order: `-iquote`, all `-I`, all `-isystem`. It doesn't know directories from `CPATH` or `CPLUS_INCLUDE_PATH`, so compiles with those get no PCH.
3. **One PCH per compile.** Given two plain `-include-pch` options, Clang uses only the last. One passed as `-Xclang -include-pch`, CMake's form, wins in either order. Clang reports neither. If the command has a PCH option in any form, pass through ([hemod#5](https://github.com/implicitF/hemod/issues/5)).
4. **No generated files, and no `QDebug` in the umbrella.** Extra visible declarations can change what template code does. Skip moc and rcc output (`*_autogen/`, `qrc_*`, `.qt/`) and every other source that the build makes. That isn't enough, because most KDE sources include their moc output at the end of the file. So also leave out every header that pulls in `qdebug.h`, found by what each header leads to and not by name. In a prototype build of `solid`, that cut the changed objects from 7 to 1. The same effect can come from other headers. For example, a source with its own `static float fabs(float)` can end up calling the library's version if the PCH has `<cmath>` and the source doesn't include it. The planner can't detect that. It happens in practice: in `taglib` 2.3.2, `stream << ' '` calls `taglib`'s own operator, because the file only includes `<iosfwd>`, and with `<sstream>` in the PCH it calls the standard library's. So each package is still compared before it is enabled ([#1](https://github.com/implicitF/oxide-suite/issues/1)).
5. **System headers only, without side effects.** Leave out project headers, headers found through a relative path (with a PCH, `__builtin_FILE()` in one gives the absolute path instead), and headers such as `<iostream>` that add symbols to every object. No list of names covers those: Boost.Asio's headers add static initialisers. So the planner also compiles an almost empty source with and without each finished PCH, and drops the PCH if the two objects differ. This takes about 0.2 s. Qt's core headers add a `qt_version_tag` reference, which was the one remaining difference in `solid`, so skip files that include no Qt header themselves, and files that share no header at all with the PCH. For both, only includes outside `#if` count: a file for another processor may have all of its includes inside one ([hemod#6](https://github.com/implicitF/hemod/issues/6)).
6. **Build with `-c`.** Gentoo's Clang config always adds linker flags, and without `-c` Clang refuses to write the PCH.
7. **Expect hard errors.** A missing or damaged PCH, or a flag mismatch that Clang does detect, fails the compile, so on a hit the wrapper waits for Clang and retries once without the PCH ([hemod#4](https://github.com/implicitF/hemod/issues/4)).
8. **No debug info.** With `-g`, a PCH gives the same code but less debug info, because Clang leaves out types that the source doesn't use. Skip groups with any `-g` option except `-g0`.
9. **No build times.** Skip sources that use `__DATE__`, `__TIME__` or `__TIMESTAMP__`. This mattered when ccache could still cache compiles with a PCH, and would have returned an object with an old time. It stays because the object of such a source is different each time, so it can't be compared.
10. **No assertions in libstdc++, no sanitizers.** With `_GLIBCXX_ASSERTIONS`, which hardened systems set and `-O0` turns on, messages contain function names. Clang writes those differently once `<chrono>` or most Qt headers were read, so the objects differ. `-fsanitize=` reorders its tables in a similar way.
11. **Let Clang write the file.** In a writable directory it writes `NAME-XXXXXXXX.pch.tmp` and renames it, so a reader never sees half a file. A killed or out-of-space build leaves the `.tmp` behind, so clean up the whole directory.

### Guardrails
* **Size limit:** all PCHs together may take a quarter of the RAM, counting what other builds have in `/dev/shm` when the planner starts. Until a PCH is built its size isn't known, so the planner counts on 64 MB for each and builds at most one per job, 32 in all, the largest groups first. A Qt PCH takes about 35 MB. Nothing is evicted while a package compiles.
* **Time limit:** no program that the planner starts may run for more than a minute.
* **No reuse between ebuilds:** each compile phase starts with an empty directory.
* **Hidden mistakes:** a file that forgets an include can compile with the PCH and fail without it. Test a package without `hemod` before reporting or fixing build errors.

---

## 6. Blood 0.0.26 Notes

From the offline guide in the toolchain, pinned to 0.0.26. "Ran" means a small test program passed; "docs" means it was only read. Blood's README calls it early pre-alpha ([hemod#11](https://github.com/implicitF/hemod/issues/11)).

| Topic | What 0.0.26 has | Checked |
|---|---|---|
| Project file | `package.blood` | ran |
| SIMD | `std.simd.u8x32.load_slice(bytes, at)`, or `load_tail(bytes, at, pad)` for the last block. `(v == std.simd.u8x32.splat('#')).bitmask()` gives a `u32`. | ran |
| `view str` | `let x: view str = s[a..b]`. Keep the annotation, or you may get a copy. A view can't outlive the string it came from. | ran |
| Bytes from `str` | `std.bytes.of_str(s)` makes a copy, so scan bytes directly to avoid copying. | ran |
| Refinement types | `type Percent = u64 where self <= 100`. `Percent(n)` stops the program on a bad value; `Percent.check(n)` returns an `Option`. | ran |
| Disk faults | `provide { std.sim.SimDisk, std.sys.SimFs, std.sys.Clock.Test }`, then `std.sim.Disk.faults(std.sim.SimFsFaults { eio_at: 0, space: 16 })`. `space` gives `ENOSPC`. | ran |
| Processes | `Process.run(std.sys.command(..))` and `run_status`. The test version always succeeds, so testing a failed Clang run needs a custom one. | ran |

`verify.spec`, the model checker in the first version of this plan, isn't in the standard library and needs a download. It was meant for the daemon's concurrency. The planner has none that would need it.

What Blood and its programs need from the computer is in "What It Needs to Run" in section 1.
