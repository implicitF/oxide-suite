# hemod

Part of [oxide-suite](../README.md). All commands on this page run from this directory, `hemod/`.

Faster C++ package builds on Gentoo, using precompiled headers that live only as long as one ebuild's compile phase.

Many C++ packages re-read the same Qt and standard library headers in every file. `hemod` compiles those headers once per package, keeps the result in RAM (`/dev/shm`), hands it to every matching compile, and deletes it when the phase ends.

**It is meant for computers with 4 to 8 threads**, such as a ThinkPad T440p or T480, or a small virtual machine. There, compiling is what a build waits for, and reading the same headers again and again is a large part of it. A processor with many cores hides that cost.

## Status

**It works in tests, and is most useful with few jobs.** It has been tested in a virtual Gentoo system, timed on a laptop, and is now installed on a real desktop and on that laptop, where it built [its first two packages](docs/PLAN.md#on-a-real-system). The design and milestones are in [docs/PLAN.md](docs/PLAN.md).

- **Done:** Milestone 0, a hand-made test to see whether the idea pays off.
- **Done:** Milestone 1, the compiler wrapper and the Portage hooks.
- **Done:** Milestone 2, the planner that finds the shared headers and builds the precompiled ones. They are off by default, and only packages in an [allowlist](portage/hemod.allow) get them.
- **Done:** Milestone 3, strict records. If anything has changed since a package was compared, it builds without precompiled headers.
- **Done:** Milestone 4, 271 packages looked at, 135 compared, 52 timed, and tests in a virtual machine.
- **In progress:** Milestone 5. Benchmarks on a laptop and with 2 and 4 cores are done, and four gaps in the records are closed. The planner and the wrapper are now in Rust, and [give the same results](docs/PLAN.md#the-rust-port) as the earlier versions. `hemod` is now in use on two real systems, with two packages so far.

## Results so far

Compile and install phases together, including everything `hemod` adds, with Clang 23.

**On a ThinkPad T480**, the kind of computer `hemod` is meant for, with an i7-8650U (4 cores, 8 threads, 8 MB of L3 cache), next to the Ryzen 9 9950X3D that is used to develop it:

| Package | Files that share a PCH | T480: Clang | T480: with `hemod` | T480 | Ryzen, 2 of 16 cores | Ryzen, 32 jobs |
|---|---|---|---|---|---|---|
| `kwidgetsaddons` 6.32.0 | 85 of 92 | 139.0 s | 61.2 s | **2.27x** | 2.17x | 1.62x |
| `solid` 6.32.0 | 84 of 104 | 145.9 s | 73.3 s | **1.99x** | 1.88x | 1.42x |
| `kcoreaddons` 6.32.0-r1 | 40 of 60 | 78.7 s | 52.6 s | **1.49x** | 1.53x | 0.97x |
| `baloo` 6.32.0 | 74 of 146 | 162.4 s | 112.1 s | **1.45x** | 1.37x | 1.09x |
| `kconfig` 6.32.0 | 25 of 49 | 63.5 s | 49.6 s | **1.28x** | 1.29x | 0.94x |
| `kcodecs` 6.32.0 | 11 of 35 | 25.5 s | 21.0 s | **1.21x** | 1.29x | 0.65x |
| `karchive` 6.32.0 | 7 of 18 | 23.3 s | 21.7 s | **1.07x** | 1.11x | 0.72x |

Even the smallest one measured gets faster there, but packages with only 4 to 6 such files may not. Very large ones gain little if their files have few headers in common: `plasma-workspace` only got about 1.04x on 4 of the Ryzen's cores, which is hardly more than two builds differ anyway. This T480 has a better cooler than a normal one, so another may get slower when it is hot. [The plan](docs/PLAN.md#milestone-5-target-hardware-and-rust-port) has all numbers with few cores.

**With 32 jobs**, the baseline that every change is checked against, `hemod` has it hardest. Preparing the headers usually takes one to three seconds even with that many cores, and small packages are built by then. Of 51 packages that were timed and come out identical, 16 get at least 5% faster, most of them with 65 or more files that share a header. `kimageannotator` is the best with 1.66x. 21 get at least 5% slower.

Half of the 271 packages that were looked at get no precompiled header at all, with any number of jobs, among them LLVM, Mesa and OpenCV.

**It changes a few programs.** Of the 135 packages that would get precompiled headers, 121 came out byte-identical with and without them. In `gwenview`, `kio`, `digikam` and `taglib`, a library changes, and ten more are left alone for other reasons. One of those, `hugin`, doesn't build with Clang at all. That is why nothing is turned on without a comparison.

[docs/PACKAGES.md](docs/PACKAGES.md) has the result for every package. Earlier versions of this page gave 1.61x and 1.46x for `kwidgetsaddons` and `solid`. Those were measured with a mistake in the benchmark that made `hemod` look slightly better.

## How it works

1. **When the compile phase starts,** the planner `hemod-plan` reads the package's list of compiles from Ninja, finds the system headers its files share, checks that everything is as in the package's record, and builds a precompiled header for each group of files with the same flags. It runs next to the first build steps, and usually takes one to three seconds with many cores, about 5 to 13 on a T480, and longer in very large packages.
2. **During it,** the compiler wrapper `hemocc++` looks up each file and adds the matching precompiled header. Anything else goes to the real compiler unchanged. If a compile fails with the header, it is repeated without it. The same happens if it read anything else than when the package was compared, and then no later file gets a header.
3. **Afterwards,** everything is deleted. Nothing runs in the background.

## Which packages use it

None, until you say so. A package only gets precompiled headers if:

- `package.env` sets `hemod.conf` for it,
- its exact version is in `/etc/portage/hemod.allow`, and
- `/etc/portage/hemod.verified` has a record of its comparison that still fits.

[`portage/hemod.allow`](portage/hemod.allow) lists the versions that were checked, and [`verified/`](verified) has the record for each. It says whether any object or installed file differs, and whether any function calls something else. It also locks what that result depends on: Clang itself, the flags, and a checksum of every file that those compiles read. After an update of Clang, GCC, glibc or Qt, or with a patch of your own, the record is stale. The package then builds normally, and Portage shows what changed. Some changes only show during the build, such as a new header that hides an old one, or another version of `moc`. Each compile is checked for those when it is done.

The records here only fit the machine they were made on. Even a system with the same Clang, glibc and Qt can have other packages whose headers get used, so make your own, as in the next section. Don't do that on a slow computer: a faster one can make them for it, but only inside an exact copy of its system. That worked for a T480, whose records took this project's fast computer about 70 seconds each. It now has both packages installed with them. [The plan](docs/PLAN.md#records-from-another-computer) says how, and what is still missing.

`hemod` doesn't use ccache for compiles with a precompiled header, so if you often build the same version again, plain Clang with ccache can be faster.

## Try it on your system

`tests/vm.sh` does the same steps as below in a virtual Gentoo system, and they worked [on a real one](docs/PLAN.md#on-a-real-system). `hemod` needs:

- Gentoo with glibc, on any x86-64 processor.
- Rust, to build it. The oldest version in Gentoo's tree, 1.90, is enough. It downloads nothing else.
- Clang 23, the only version that it has been tested with.
- Ninja.

1. As your normal user, compare the package. This builds it twice in a scratch directory and installs nothing. Its build dependencies have to be installed and its source downloaded.

   ```sh
   tests/compare-package.sh --record /var/db/repos/gentoo/CATEGORY/PACKAGE/PACKAGE-VERSION.ebuild
   ```

   This takes longer than two builds, so it only pays off for a version that you build several times. On a T480 it took over 6 minutes for `kwidgetsaddons`, which has to be built five more times to make up for it, all before an update of Clang, GCC, glibc or Qt makes the record stale. Other packages need more.

   If it passes, the record is in `verified/CATEGORY/PACKAGE-VERSION.txt`. If it doesn't, leave the package alone. Then see whether it is any faster, with `JOBS=$(nproc) bench/m4/bench.sh` and the same file: small packages often aren't.
2. Install `hemod` to `/usr/local` with `make`, and then `make install` as root.
3. Turn it on for that package, as root:

   ```sh
   echo 'source /usr/local/share/hemod/bashrc' >> /etc/portage/bashrc    # below any hooks of your own
   mkdir -p /etc/portage/env /etc/portage/package.env /etc/portage/hemod.verified/CATEGORY
   cp /usr/local/share/hemod/hemod.conf /etc/portage/env/
   echo '=CATEGORY/PACKAGE-VERSION hemod.conf' >> /etc/portage/package.env/hemod
   echo 'CATEGORY/PACKAGE-VERSION' >> /etc/portage/hemod.allow
   cp verified/CATEGORY/PACKAGE-VERSION.txt /etc/portage/hemod.verified/CATEGORY/
   ```

The build log then has a line such as `hemod: 85 of 92 C++ compiles can use a PCH`. This also builds the package with Clang instead of GCC, even when its record is stale and it gets no precompiled header.

After a system update, see which records are stale. This takes a few seconds:

```sh
tests/renew-records.sh --check
```

Without `--check`, it compares those packages again, and then shows the commands that put the new records in place. A stale record does no harm: the package just builds without precompiled headers. A new version of a package needs its own comparison, as in step 1, and its own lines in both lists.

To turn `hemod` off again, remove the line from `package.env`. To get the package back as it was, then build it once more with `emerge --oneshot --usepkg=n =CATEGORY/PACKAGE-VERSION`. If your `FEATURES` have `buildpkg`, the version built with `hemod` is also in your binary packages, and `emerge --usepkg` may take it later. To avoid that, set `FEATURES=-buildpkg` when you build with `hemod`.

To remove `hemod`, first delete its lines from both `package.env` and `bashrc`, or those packages no longer find a compiler. Then run `make uninstall`.

## Why it needs care

Clang can accept a precompiled header that doesn't quite match and produce a different program without any warning. The [safety rules](docs/PLAN.md#pch-safety-rules) list the cases found so far, and the [`safety` issues](https://github.com/implicitF/oxide-suite/labels/safety) track the open ones.

Gentoo also turns precompiled headers off on purpose in its build scripts. Please don't report problems to Gentoo for packages built with `hemod`.

## Run the tests

They need Gentoo, Clang, Ninja and Rust, run as a normal user, and don't touch `/etc/portage`. All but `vm.sh`, `target.sh` and `compare-package.sh` take less than a minute each.

```sh
tests/shim.sh           # the wrapper and the key
tests/portage.sh        # the hooks, with ebuild
tests/portage-root.sh   # the hooks, with emerge as root inside a private namespace
tests/plan.sh           # planner and wrapper together, on small projects
tests/symbols.sh        # the check for functions that call something else
tests/compare.sh        # compare-package.sh notices faults, and renew-records.sh finds stale records
tests/allowlist.sh      # every package in the allowlist has a record that passed
tests/vm.sh DIR         # hemod installed and used in a virtual Gentoo system, see tests/vm/build.sh
tests/target.sh DIR     # records made here, used on a virtual slower computer, see tests/target/build.sh
make -C rust check      # the planner's own tests
tests/compare-package.sh FILE.ebuild   # a whole package, with and without hemod
```

The first versions, a wrapper in C (`shim-c`) and a planner in Blood (`planner-blood`), are still here to compare with. That needs [Blood](docs/PLAN.md#6-blood-0026-notes) 0.0.26 and a processor with AVX2:

```sh
make -C shim-c && make -C planner-blood
tests/parity.py                          # both wrappers with the same random commands, lists and environments
bench/m5/parity.sh OUT FILE.ebuild...    # both planners with real packages, which are only configured
HEMOD_SHIM=c HEMOD_PLANNER=blood tests/plan.sh   # one of the tests above with the first versions
```

## Repeat the benchmarks

They need Gentoo, Clang, the package's build dependencies, and its source tarball already downloaded. They run as a normal user, install nothing and don't touch `/etc/portage`. Use an idle machine. Without `JOBS`, they use 32 jobs.

```sh
bench/m4/bench.sh -v "gcc clang hemod" /var/db/repos/gentoo/kde-frameworks/kwidgetsaddons/kwidgetsaddons-6.32.0.ebuild
```

To see how it does on a smaller computer, put `bench/m5/limited.sh` in front. This one uses 4 cores with both of their threads, and 8 GB of memory:

```sh
JOBS=8 bench/m5/limited.sh 4 8G bench/m4/bench.sh -p 3 /var/db/repos/gentoo/kde-frameworks/kwidgetsaddons/kwidgetsaddons-6.32.0.ebuild
```

`-p 3` also runs the planner alone three times, and shows what it needs itself and what Clang needs. The raw results are in `bench/m5/results`.

`bench/m4` also has the scripts that look at many packages at once, and all raw results. The hand-made test from Milestone 0 is in `bench/m0`.

## How work happens here

`hemod` had [its own repository](https://github.com/implicitF/hemod) until 2026-12-31. Closed issues and
pull requests are still there, and are called `hemod#1` and so on. The open ones are here.

- Problems and open questions go in [issues](https://github.com/implicitF/oxide-suite/issues).
- Changes go through pull requests that link the issue they fix.

## License

Copyright 2026 implicitF

Distributed under the terms of the [GNU General Public License v2](../LICENSE).
