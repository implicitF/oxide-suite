# oxide-suite

Two tools that make Gentoo build C++ packages from source in less time, on one computer:

- **`alloy`** compiles C++ files in groups, so that headers are read once for each group. Only
  groups that were checked to mean the same as their files alone are used.
- **`lockjaw`** lets all packages that are being compiled share one pool of job slots, and
  starts no more jobs than there is memory for.

Nothing runs in the background between builds, nothing is sent anywhere, and a check can't be
skipped. Each tool does nothing until it is turned on for a package. They belong next to
[`hemod`](https://github.com/implicitF/hemod), which shares precompiled headers. For one package, use either `hemod` or `alloy`.

Why things are the way they are, and what was left out: [docs/PLAN.md](docs/PLAN.md).

**State:** `lockjaw` is in use on one computer, for all packages. Builds with Ninja, Make
and Cargo take their jobs from the pool. Go doesn't, but builds as before. `alloy` was tried
with real packages in scratch directories, and isn't in use yet.

## Results

### `alloy`

Time of the compile phase, normal and in groups. Both are built with Clang, on a desktop with
32 threads. The builds with 8 jobs are closer to a laptop, but a laptop will need longer.

| Package | 8 jobs | in groups | | 32 jobs | in groups | |
|---|---|---|---|---|---|---|
| KWin 6.7.6 | 244.7 s | 110.8 s | 2.2x | 114.3 s | 63.2 s | 1.8x |
| Protobuf 31.1 | 69.5 s | 29.7 s | 2.3x | 34.0 s | 16.4 s | 2.1x |
| HarfBuzz 12.3.2 | 36.1 s | 21.3 s | 1.7x | 23.9 s | 19.7 s | 1.2x |
| Poppler 26.09.0 | 33.6 s | 18.7 s | 1.8x | 15.6 s | 11.2 s | 1.4x |
| Solid 6.32.0 | 24.0 s | 10.5 s | 2.3x | 12.9 s | 7.7 s | 1.7x |
| KWidgetsAddons 6.32.0 | 22.1 s | 9.5 s | 2.3x | 11.0 s | 6.6 s | 1.7x |

Each was measured once, and KWin with 32 jobs twice. In every build, the exported symbols and needed libraries of all
programs were as without groups, and all other files were identical. Inline functions can
differ: whether a copy is left depends on the optimizer.

**When it pays off.** Each new version of a package needs its groups to be found again, and
that takes longer than one build saves on the same computer: about 5 minutes for KWin, to
save 1 to 2. So `alloy` is for packages that are built several times on the same system.

It is no good for making builds on a slower computer faster. To find the groups, the fast one
has to build the whole package with the other's compiler, headers and options. That gives a
finished package, which the slower one can install in seconds. Portage can do that already
(`buildpkg` and a binary package host).

### `lockjaw`

Poppler and Protobuf at the same time, each with 32 jobs, with a limit of 8 GB for both:

| | Time | |
|---|---|---|
| without `lockjaw` | 23.8 s | 6 compiles killed, both packages failed |
| with `lockjaw` | 50.1 s | both finished, at most 5.5 GB used |

Poppler, Protobuf and Solid at the same time with `-j32 -l34`, and enough memory: 70.6 s
without `lockjaw`, and 61.6 s with it (one run each). At the tightest moment, 7 GB more memory
were free. For one package alone it costs nothing that can be measured: Solid takes 13.2 s
with and without it (three builds each).

64 small programs instead of compiles, with a limit of 4 GB for all of them. A quarter use
1000 MB each, and the others 150 MB:

| | Time | |
|---|---|---|
| 16 jobs | 6.9 s | 8 to 9 of them killed |
| 8 jobs | 13.9 s | all finished |
| 4 jobs | 26.5 s | all finished |
| 16 jobs with `lockjaw` | 12.5 to 14.3 s | all finished |

## How `alloy` is used

1. `tests/compare-package.sh --record FILE.ebuild` finds the groups of one version of a
   package. It builds the package with and without them, as a normal user in a scratch
   directory, and compares everything that would be installed. If all is well, it writes a
   record to `verified/alloy/`.
2. The record goes to `/etc/portage/alloy.verified/`, and a line `CATEGORY/PACKAGE-VERSION` to
   `/etc/portage/alloy.allow`.
3. The package gets `CXX="alloycc++"` and `ALLOY_ENABLE="yes"` in an env file.

If the compiler, its options, a build step or a header is different later, the record is
stale. Then the package builds without groups, and Portage shows a warning with the reason.

Only Clang and Ninja are supported. `alloy show FILE.ll NAME` shows how a function is compared.

## How `lockjaw` is used

`LOCKJAW_ENABLE="yes"` in `make.conf`, or in an env file for some packages. It takes the number
of jobs from `MAKEOPTS`. GNU Make 4.4, Ninja 1.13 and Cargo use the shared pool. Others still
see the number of jobs, and use that as before.

## Building, installing and testing

    make            # needs Rust 1.90; no other crates are downloaded
    make install    # as root, to /usr/local. Changes nothing in /etc/portage

To turn it on, add `source /usr/local/share/oxide/bashrc` to `/etc/portage/bashrc`, after any
hooks of your own and before the line of `hemod`, and set the variables above. To turn it off, remove them, then
`make uninstall`. `alloy learn` runs from this directory, and isn't needed where packages are
only built.

    make check
    tests/lockjaw.sh
    tests/alloy.sh
    tests/hooks.sh
    tests/portage-root.sh     # emerge as root, in a private user namespace
    tests/lockjaw-memory.sh   # needs a systemd user session, and about 4 GB of memory
