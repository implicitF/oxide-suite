# oxide-suite

Three tools that make Gentoo build packages from source in less time, on one computer.

| | What it does | Best for |
|---|---|---|
| **`lockjaw`** | All packages that are being compiled share one pool of job slots. No more jobs start than there is memory for. | several packages at once with many jobs, or little memory |
| **`hemod`** | Compiles the headers that many C++ files share only once per package, and keeps them in memory until the package is built. | 4 to 8 threads, and versions that you build several times |
| **`alloy`** | Compiles C++ files in groups, so that each group reads its headers only once. | C++ packages that you build several times on the same system |

Each tool does nothing until you turn it on. Nothing runs between builds, and nothing is sent
anywhere. `hemod` and `alloy` only do something for packages that were compared with a normal
build first, and stop by themselves when anything that comparison depends on has changed.

**Which one?** `lockjaw` keeps builds from running out of memory. It works with any compiler and
needs no preparation, but only sometimes saves time: on a laptop it saved none. `hemod` and `alloy`
save up to 58 % and 70 % of the compile time there. They need Clang, and a comparison for each new version of a package
that takes longer than two builds. `lockjaw` works together with either of them. For one package,
use `hemod` or `alloy`, not both.

## State

This is young. It was all made in the last days of 2026, and tested on few computers.

- **`lockjaw`** is turned on for all packages on one desktop. Two packages were installed with
  it so far. The others were built in scratch directories.
- **`hemod`** is installed on that desktop and on a ThinkPad T480, and turned on for two
  packages. It has [its own page](hemod/README.md) with all the details.
- **`alloy`** was only tried in scratch directories, on both computers. No package was installed
  with it yet.

## Results

### All three on a laptop

The compile phase only, with Clang 23 and `-j8`, on a ThinkPad T480 (i7-8650U, 4 cores and 8
threads, 32 GB of memory):

| Package | Clang | `hemod` | | `alloy` | | `lockjaw` |
|---|---|---|---|---|---|---|
| KWin 6.7.6-r1 | 1587.1 s | | | 668.0 s | 2.4x | |
| Poppler 26.09.0 | 191.6 s | | | 92.4 s | 2.1x | 193.8 s |
| Solid 6.32.0 | 140.5 s | 69.3 s | 2.0x | 43.9 s | 3.2x | 143.1 s |
| KWidgetsAddons 6.32.0 | 134.5 s | 57.7 s | 2.3x | 39.7 s | 3.4x | 136.3 s |
| HarfBuzz 12.3.2 | 85.1 s | | | 45.2 s | 1.9x | 86.1 s |
| KCoreAddons 6.32.0-r1 | 75.0 s | 49.2 s | 1.5x | 30.4 s | 2.5x | 75.8 s |

These are averages of two runs, which were at most 1.1 s apart. KWin ran once. Empty fields were
not measured.

Solid, Poppler and HarfBuzz at the same time. Nothing failed in any of these:

| | Runs | Clang | `lockjaw` | `lockjaw` and `alloy` |
|---|---|---|---|---|
| `-j8 -l10` | 2 | 443.9 s | 448.9 s | 191.8 s, 2.3x |
| `-j8 -l10`, limit of 6 GB | 1 | 438.4 s | 447.6 s | |
| `-j8` | 1 | 428.3 s, 3.6 GB used | 434.6 s, 2.3 GB used | |
| `-j8`, limit of 4 GB | 1 | 428.2 s, 3.4 GB used | 435.9 s, 2.7 GB used | |

- **`lockjaw` alone saved no time here.** Every build took 1 to 2 % longer with it. Without a load
  limit it used 0.7 to 1.4 GB less memory, but there was enough in all of these tests.
- **Finding the groups for `alloy` is not in these times.** It was done on the desktop below, in a
  copy of the laptop's system, and so were the comparisons for `hemod`.
- **This T480 cools better than a normal one.** It has a PTM7950 thermal pad and the cooler with two
  heat pipes from the model with an NVIDIA chip, and that chip is not in use. It reached 89 °C at
  most and 68 °C on average, and ran at its power limit of 25 W. A normal one may be slower.

`tests/benchmark.sh` made these numbers, and can do the same on your computer.

### `lockjaw`

On a desktop with 32 threads. Poppler and Protobuf at the same time, each with 32 jobs, with a
limit of 8 GB for both:

| | Time | |
|---|---|---|
| without `lockjaw` | 23.8 s | 6 compiles killed, both packages failed |
| with `lockjaw` | 50.1 s | both finished, at most 5.5 GB used |

With enough memory, it saves less. Poppler, Protobuf and Solid at the same time with `-j32 -l34`
took 70.6 s without it and 61.6 s with it (one run each), and left 7 GB more memory free at the
tightest moment. One package alone gets no faster: Solid takes 13.2 s both ways.

It can say that more jobs ran at once than you allow. CMake starts
[up to 16 small programs on one job slot](https://github.com/implicitF/oxide-suite/issues/14).
In the two builds where that was counted, there were never more compilers at once than allowed.

### `hemod`

Compile and install phases together, on the same T480, from an earlier measurement:

| Package | Clang | with `hemod` | |
|---|---|---|---|
| KWidgetsAddons 6.32.0 | 139.0 s | 61.2 s | 2.3x |
| Solid 6.32.0 | 145.9 s | 73.3 s | 2.0x |
| KCoreAddons 6.32.0-r1 | 78.7 s | 52.6 s | 1.5x |
| Baloo 6.32.0 | 162.4 s | 112.1 s | 1.4x |
| KArchive 6.32.0 | 23.3 s | 21.7 s | 1.1x |

With many cores it helps less, and small packages can get slower. Of 271 packages that were
looked at, half get no shared headers at all. Of the 135 that were compared, 121 came out
byte for byte the same as with Clang alone. Only such packages may use it.

### `alloy`

The compile phase only, with Clang, on a desktop with 32 threads:

| Package | 8 jobs | in groups | | 32 jobs | in groups | |
|---|---|---|---|---|---|---|
| KWin 6.7.6 | 244.7 s | 110.8 s | 2.2x | 116.4 s | 64.3 s | 1.8x |
| Protobuf 31.1 | 69.5 s | 29.7 s | 2.3x | 35.9 s | 16.7 s | 2.1x |
| HarfBuzz 12.3.2 | 36.1 s | 21.3 s | 1.7x | 25.4 s | 19.8 s | 1.3x |
| Poppler 26.09.0 | 33.6 s | 18.7 s | 1.8x | 16.0 s | 11.4 s | 1.4x |
| Solid 6.32.0 | 24.0 s | 10.5 s | 2.3x | 13.2 s | 7.8 s | 1.7x |
| KWidgetsAddons 6.32.0 | 22.1 s | 9.5 s | 2.3x | 11.4 s | 7.0 s | 1.6x |
| Mesa 26.2.7 | | | | 52.0 s | 50.0 s | 1.04x |

Each was measured once. The times with 8 jobs are from before the fix below, with nearly the same
groups. Mesa gains almost nothing, because most of it is C.

The programs are not byte for byte the same as without groups, because the optimizer sees more at
once. What is the same: the code before optimization, the exported symbols, the needed libraries,
and all other files.

**Don't use records that start with `alloy 2`.** They are from before two mistakes were fixed:
[groups were compiled in another order than they were checked in](https://github.com/implicitF/oxide-suite/issues/12),
so one group in KWin got other code, and
[a build could fail](https://github.com/implicitF/oxide-suite/issues/11) if a group needed a file
that the build makes later. All records here are new, and this version refuses the old ones.

**Finding the groups takes longer than one build saves:** about 5 minutes for KWin, to save 1 to 2
each time. So it only pays off if you build the same version several times on the same system.

`hemod` has the same limit. On the T480, comparing KWidgetsAddons paid off after the fifth
build. Neither is the way to help a slow computer with a fast one: a fast one can build the
finished package for it, and Portage can already install that (`buildpkg` and a binary package host).

## What they need

| | `lockjaw` | `hemod` | `alloy` |
|---|---|---|---|
| Compiler | any | Clang, tested with 23 | Clang, tested with 23 |
| Build tool | GNU Make 4.4, Ninja 1.13 or Cargo take their jobs from the pool. Others, such as Go, build as before. | Ninja | Ninja |
| Per package | nothing | a record that fits this system | a record that fits this system |

They were only tested on Gentoo on x86-64 with glibc. Building them needs Rust 1.90 or newer, and
downloads nothing.
If your system uses GCC, a package with `hemod` or `alloy` is built with Clang instead.

## Installing

    make            # builds all three
    make install    # as root, to /usr/local. Changes nothing in /etc/portage

For `hemod` alone, use `make -C hemod` and `make -C hemod install`.

### Turning on `lockjaw`

1. Add this line to `/etc/portage/bashrc`. It has to be below any hooks of your own, and above
   the line of `hemod` if you use that, or `hemod` would run twice:

       source /usr/local/share/oxide/bashrc

2. Add `LOCKJAW_ENABLE="yes"` to `/etc/portage/make.conf`. For some packages only, put it into
   an env file for them instead.

It takes the number of jobs from `MAKEOPTS`. The build log then has a line such as
`lockjaw: 182 jobs seen, up to 32 at once, the largest used 381 MiB`.

### Turning on `hemod`

Its page has [the steps](hemod/README.md#try-it-on-your-system).

### Turning on `alloy`

It uses the same line in `bashrc` as `lockjaw`. Then, for each version of a package:

1. As a normal user, find its groups. This builds the package with and without them in a scratch
   directory, and compares what would be installed:

       tests/compare-package.sh --record /var/db/repos/gentoo/CATEGORY/PACKAGE/PACKAGE-VERSION.ebuild

2. If that ends with 0 problems, turn it on as root:

       mkdir -p /etc/portage/alloy.verified/CATEGORY /etc/portage/env /etc/portage/package.env
       cp verified/alloy/CATEGORY/PACKAGE-VERSION.txt /etc/portage/alloy.verified/CATEGORY/
       echo 'CATEGORY/PACKAGE-VERSION' >> /etc/portage/alloy.allow
       printf 'CC="clang"\nCXX="alloycc++"\nALLOY_ENABLE="yes"\n' > /etc/portage/env/alloy.conf
       echo '=CATEGORY/PACKAGE-VERSION alloy.conf' >> /etc/portage/package.env/alloy

The records in `verified/alloy` are from the desktop above and only fit that system. When a
record doesn't fit any more, the package builds without groups, and Portage shows a warning
with the reason.

### Turning them off

Remove the lines and settings from `/etc/portage` first, or packages that name `hemocc++` or
`alloycc++` no longer find a compiler. Then run `make uninstall` as root. It removes all three.
What `lockjaw` remembers about packages is in `/var/cache/lockjaw`.

## Tests

As a normal user. None of them changes the system.

    make check                # the Rust parts of all three
    tests/lockjaw.sh
    tests/lockjaw-memory.sh   # needs a systemd user session, and about 4 GB of memory
    tests/alloy.sh
    tests/hooks.sh            # the hooks of all three together
    tests/portage-root.sh     # emerge as root, in a private user namespace

To measure how long packages take with and without the tools, use `tests/benchmark.sh`. What it
needs is explained at its top.

`hemod` has [more of its own](hemod/README.md#run-the-tests).

## Where things are

- `crates/`: `lockjaw` and `alloy`, `portage/`: their hooks, `verified/alloy/`: the records
- `hemod/`: all of `hemod`, with its own documents, tests and records
- [docs/PLAN.md](docs/PLAN.md): how `lockjaw` and `alloy` work, why, and what was left out
- [hemod/docs/PLAN.md](hemod/docs/PLAN.md): the same for `hemod`, with all its measurements

Problems and open questions are in the [issues](https://github.com/implicitF/oxide-suite/issues).
Please don't report problems to Gentoo for packages that were built with one of these tools.

## License

Copyright 2026 implicitF

Distributed under the terms of the [GNU General Public License v2](LICENSE), as Gentoo itself.
This is for everything in this repository, `hemod` included.
