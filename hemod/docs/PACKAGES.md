# Compared packages

Made by [`bench/m4/table.py`](../bench/m4/table.py) from the results in [`bench/m4/results`](../bench/m4/results). See Milestone 4 in [PLAN.md](PLAN.md) for what they mean.

271 installed packages with C++ code that build with CMake or Meson were looked at. 135 of them would get precompiled headers, for 5,217 of all 45,889 compiles. Those were built with and without them: in 121, every file is identical and no function calls anything else. The rest are listed under "Leave these alone".

**A line here doesn't turn anything on, and doesn't replace a comparison on your own system.** The results hold for exactly these versions, built with Clang 23.1.6 and `-O2 -march=znver5` on one computer.

## Identical and faster

Compile and install phases together, with everything `hemod` adds, at 32 jobs on a Ryzen 9 9950X3D. Median of 2 to 5 rounds, one build at a time.

| Package | Compiles with a PCH | Clang | With `hemod` | Speedup |
|---|---|---|---|---|
| `media-libs/kimageannotator` 0.7.2 | 150 of 175 | 13.5 s | 8.2 s | 1.66x |
| `kde-frameworks/kwidgetsaddons` 6.32.0 | 85 of 92 | 12.0 s | 7.4 s | 1.62x |
| `kde-frameworks/ktexteditor` 6.32.0-r1 | 142 of 164 | 21.8 s | 14.8 s | 1.47x |
| `kde-frameworks/solid` 6.32.0 | 84 of 104 | 14.0 s | 9.8 s | 1.42x |
| `sys-libs/kpmcore` 26.08.3 | 131 of 141 | 10.0 s | 7.1 s | 1.42x |
| `kde-frameworks/modemmanager-qt` 6.32.0 | 84 of 86 | 16.0 s | 12.3 s | 1.29x |
| `kde-frameworks/attica` 6.32.0 | 67 of 73 | 8.0 s | 6.7 s | 1.18x |
| `app-text/qpdf` 12.4.2-r1 | 225 of 269 | 13.3 s | 11.5 s | 1.16x |
| `kde-apps/dolphin` 26.08.3 | 73 of 197 | 27.7 s | 25.4 s | 1.09x |
| `kde-frameworks/baloo` 6.32.0 | 74 of 146 | 14.0 s | 12.8 s | 1.09x |
| `kde-apps/okular` 26.08.3 | 91 of 201 | 25.7 s | 23.7 s | 1.08x |
| `media-libs/mlt` 7.42.0 | 104 of 227 | 27.3 s | 25.2 s | 1.08x |
| `kde-frameworks/kxmlgui` 6.32.0 | 29 of 39 | 5.8 s | 5.4 s | 1.08x |
| `kde-frameworks/knewstuff` 6.32.0 | 38 of 93 | 12.9 s | 12.1 s | 1.06x |
| `kde-frameworks/kpeople` 6.32.0 | 27 of 40 | 7.0 s | 6.6 s | 1.06x |
| `kde-frameworks/bluez-qt` 6.32.0 | 47 of 114 | 14.3 s | 13.6 s | 1.05x |

### By size

The more compiles share a precompiled header, the more likely it pays off. With 32 jobs and fewer than about 40 such compiles, the time to plan and build it usually costs more than it saves.

| Compiles with a PCH | Packages | Median | Range | At least 5% faster | At least 5% slower |
|---|---|---|---|---|---|
| 80 or more | 10 | 1.36x | 1.04x to 1.66x | 9 | 0 |
| 40 to 79 | 11 | 1.02x | 0.88x to 1.18x | 4 | 2 |
| 20 to 39 | 19 | 0.96x | 0.88x to 1.08x | 3 | 9 |
| fewer than 20 | 11 | 0.83x | 0.65x to 0.99x | 0 | 10 |

## With 8 jobs

The same processor with 8 jobs instead of 32, as a first hint for machines with fewer cores. Their cores are also slower. Milestone 5 in [PLAN.md](PLAN.md#milestone-5-target-hardware-and-rust-port) has times from a ThinkPad T480.

| Package | Compiles with a PCH | Clang | With `hemod` | Speedup | With 32 jobs |
|---|---|---|---|---|---|
| `kde-frameworks/kwidgetsaddons` 6.32.0 | 85 of 92 | 21.8 s | 11.2 s | 1.95x | 1.62x |
| `kde-frameworks/solid` 6.32.0 | 84 of 104 | 23.4 s | 13.7 s | 1.71x | 1.42x |
| `kde-frameworks/kpeople` 6.32.0 | 27 of 40 | 9.7 s | 7.3 s | 1.34x | 1.06x |
| `kde-frameworks/kcoreaddons` 6.32.0-r1 | 40 of 60 | 12.7 s | 10.3 s | 1.23x | 0.97x |
| `kde-frameworks/kconfig` 6.32.0 | 25 of 49 | 12.6 s | 11.6 s | 1.09x | 0.94x |
| `kde-frameworks/kcodecs` 6.32.0 | 11 of 35 | 4.3 s | 4.6 s | 0.95x | 0.65x |
| `kde-frameworks/karchive` 6.32.0 | 7 of 18 | 4.3 s | 5.0 s | 0.87x | 0.72x |

## Identical, but not worth it with 32 jobs

Less than 5% faster, or slower.

| Package | Compiles with a PCH | Clang | With `hemod` | Speedup |
|---|---|---|---|---|
| `kde-plasma/plasma-workspace` 6.7.6-r1 | 186 of 1190 | 129.2 s | 124.1 s | 1.04x |
| `kde-frameworks/kcontacts` 6.32.0 | 39 of 47 | 8.8 s | 8.4 s | 1.04x |
| `kde-plasma/drkonqi` 6.7.6 | 53 of 108 | 12.6 s | 12.3 s | 1.03x |
| `kde-plasma/discover` 6.7.6 | 48 of 95 | 14.1 s | 13.9 s | 1.02x |
| `kde-plasma/kdeplasma-addons` 6.7.6 | 40 of 360 | 29.9 s | 29.7 s | 1.01x |
| `kde-plasma/breeze` 6.7.6 | 30 of 71 | 10.0 s | 10.0 s | 1.00x |
| `kde-plasma/kwayland` 6.7.6 | 23 of 51 | 5.7 s | 5.7 s | 1.00x |
| `kde-apps/konsole` 26.08.3 | 37 of 165 | 22.0 s | 22.1 s | 0.99x |
| `app-text/doxygen` 1.16.1 | 9 of 139 | 25.9 s | 26.2 s | 0.99x |
| `kde-frameworks/kguiaddons` 6.32.0 | 22 of 47 | 6.6 s | 6.7 s | 0.99x |
| `dev-qt/qttools` 6.12.1 | 75 of 109 | 21.7 s | 22.1 s | 0.98x |
| `kde-frameworks/kcoreaddons` 6.32.0-r1 | 40 of 60 | 7.8 s | 8.0 s | 0.97x |
| `kde-frameworks/kunitconversion` 6.32.0 | 30 of 32 | 3.1 s | 3.2 s | 0.97x |
| `kde-frameworks/syntax-highlighting` 6.32.0-r1 | 20 of 37 | 13.1 s | 13.7 s | 0.96x |
| `kde-frameworks/kconfig` 6.32.0 | 25 of 49 | 9.8 s | 10.4 s | 0.94x |
| `media-libs/zxing-cpp` 2.3.0-r1 | 57 of 107 | 3.1 s | 3.3 s | 0.94x |
| `gui-apps/sddm` 0.21.0_p20260819-r1 | 25 of 78 | 7.5 s | 8.0 s | 0.94x |
| `kde-frameworks/kquickcharts` 6.32.0 | 27 of 50 | 7.3 s | 7.9 s | 0.92x |
| `kde-plasma/libksysguard` 6.7.6 | 30 of 95 | 15.8 s | 17.2 s | 0.92x |
| `kde-plasma/plasma-pa` 6.7.6 | 24 of 70 | 8.6 s | 9.4 s | 0.91x |
| `kde-plasma/powerdevil` 6.7.6 | 24 of 153 | 15.5 s | 17.0 s | 0.91x |
| `kde-plasma/bluedevil` 6.7.6 | 27 of 79 | 8.5 s | 9.5 s | 0.89x |
| `kde-frameworks/krunner` 6.32.0 | 9 of 11 | 3.4 s | 3.8 s | 0.89x |
| `media-libs/opentimelineio` 0.18.1 | 31 of 36 | 2.2 s | 2.5 s | 0.89x |
| `kde-plasma/plasma-vault` 6.7.6 | 24 of 33 | 5.7 s | 6.5 s | 0.88x |
| `games-engines/box2d` 2.4.2-r1 | 43 of 45 | 0.60 s | 0.68 s | 0.88x |
| `kde-frameworks/kservice` 6.32.0 | 19 of 27 | 4.9 s | 5.7 s | 0.86x |
| `kde-frameworks/kbookmarks` 6.32.0 | 11 of 17 | 4.4 s | 5.1 s | 0.86x |
| `kde-frameworks/kconfigwidgets` 6.32.0 | 15 of 18 | 3.0 s | 3.6 s | 0.84x |
| `kde-frameworks/threadweaver` 6.32.0-r1 | 18 of 33 | 2.9 s | 3.5 s | 0.83x |
| `kde-apps/kwalletmanager` 26.08.3 | 18 of 29 | 4.5 s | 5.6 s | 0.81x |
| `kde-frameworks/kparts` 6.32.0 | 15 of 18 | 3.2 s | 4.0 s | 0.80x |
| `kde-frameworks/karchive` 6.32.0 | 7 of 18 | 3.3 s | 4.6 s | 0.72x |
| `dev-libs/double-conversion` 3.4.0 | 8 of 8 | 0.64 s | 0.96 s | 0.66x |
| `kde-frameworks/kcodecs` 6.32.0 | 11 of 35 | 2.4 s | 3.7 s | 0.65x |

## Identical, not timed

| Package | Compiles with a PCH |
|---|---|
| `app-i18n/uchardet` 0.0.8 | 6 of 51 |
| `dev-libs/kirigami-addons` 1.16.1 | 10 of 296 |
| `dev-libs/protobuf` 31.1 | 14 of 376 |
| `dev-qt/qtmultimedia` 6.12.1 | 25 of 105 |
| `dev-qt/qtpositioning` 6.12.1 | 4 of 13 |
| `kde-apps/ark` 26.08.3 | 20 of 83 |
| `kde-apps/baloo-widgets` 26.08.3 | 10 of 21 |
| `kde-apps/filelight` 26.08.3 | 6 of 24 |
| `kde-apps/kcalc` 26.08.3 | 9 of 42 |
| `kde-apps/kio-extras` 26.08.3 | 12 of 108 |
| `kde-apps/libkdcraw` 26.08.3 | 4 of 6 |
| `kde-frameworks/kauth` 6.32.0 | 9 of 23 |
| `kde-frameworks/kcmutils` 6.32.0 | 9 of 53 |
| `kde-frameworks/kcolorscheme` 6.32.0 | 4 of 7 |
| `kde-frameworks/kcompletion` 6.32.0 | 8 of 12 |
| `kde-frameworks/kdeclarative` 6.32.0 | 5 of 45 |
| `kde-frameworks/kdnssd` 6.32.0 | 8 of 17 |
| `kde-frameworks/kfilemetadata` 6.32.0 | 14 of 61 |
| `kde-frameworks/kholidays` 6.32.0 | 10 of 23 |
| `kde-frameworks/kiconthemes` 6.32.0 | 5 of 22 |
| `kde-frameworks/kimageformats` 6.32.0 | 4 of 60 |
| `kde-frameworks/kirigami` 6.32.0-r1 | 30 of 269 |
| `kde-frameworks/kitemmodels` 6.32.0 | 10 of 20 |
| `kde-frameworks/kitemviews` 6.32.0 | 9 of 12 |
| `kde-frameworks/kjobwidgets` 6.32.0 | 6 of 19 |
| `kde-frameworks/knotifications` 6.32.0 | 6 of 18 |
| `kde-frameworks/knotifyconfig` 6.32.0 | 4 of 6 |
| `kde-frameworks/kstatusnotifieritem` 6.32.0 | 4 of 15 |
| `kde-frameworks/ksvg` 6.32.0 | 8 of 15 |
| `kde-frameworks/ktextwidgets` 6.32.0 | 8 of 11 |
| `kde-frameworks/kwindowsystem` 6.32.0 | 12 of 55 |
| `kde-frameworks/prison` 6.32.0 | 11 of 34 |
| `kde-frameworks/purpose` 6.32.0 | 9 of 73 |
| `kde-frameworks/sonnet` 6.32.0 | 14 of 38 |
| `kde-plasma/aurorae` 6.7.6 | 9 of 31 |
| `kde-plasma/kactivitymanagerd` 6.7.6 | 5 of 44 |
| `kde-plasma/kde-gtk-config` 6.7.6 | 12 of 35 |
| `kde-plasma/kdecoration` 6.7.6 | 7 of 12 |
| `kde-plasma/keditfiletype` 6.7.6 | 10 of 17 |
| `kde-plasma/kglobalacceld` 6.7.6 | 5 of 15 |
| `kde-plasma/kinfocenter` 6.7.6 | 12 of 102 |
| `kde-plasma/kmenuedit` 6.7.6 | 6 of 14 |
| `kde-plasma/krdp` 6.7.6 | 8 of 32 |
| `kde-plasma/kscreenlocker` 6.7.6 | 6 of 36 |
| `kde-plasma/ksystemstats` 6.7.6 | 11 of 56 |
| `kde-plasma/kwin` 6.7.6-r1 | 54 of 993 |
| `kde-plasma/libkscreen` 6.7.6 | 14 of 61 |
| `kde-plasma/libplasma` 6.7.6 | 6 of 181 |
| `kde-plasma/plasma-activities-stats` 6.7.6-r1 | 7 of 14 |
| `kde-plasma/plasma-browser-integration` 6.7.6 | 10 of 23 |
| `kde-plasma/plasma-disks` 6.7.6 | 9 of 24 |
| `kde-plasma/plasma-firewall` 6.7.6 | 9 of 24 |
| `kde-plasma/plasma-integration` 6.7.6 | 14 of 56 |
| `kde-plasma/plasma-systemmonitor` 6.7.6 | 10 of 68 |
| `kde-plasma/plasma5support` 6.7.6 | 19 of 96 |
| `kde-plasma/print-manager` 6.7.6 | 17 of 61 |
| `kde-plasma/spectacle` 6.7.6 | 14 of 115 |
| `kde-plasma/systemsettings` 6.7.6 | 6 of 25 |
| `kde-plasma/xdg-desktop-portal-kde` 6.7.6 | 34 of 127 |
| `media-gfx/inkscape` 1.4.4-r1 | 5 of 1061 |
| `media-gfx/skanpage` 26.08.3 | 10 of 20 |
| `media-libs/glu` 9.0.3 | 10 of 146 |
| `media-libs/kcolorpicker` 0.3.1-r1 | 6 of 11 |
| `media-libs/kquickimageeditor` 0.7.0.1 | 12 of 42 |
| `media-libs/shaderc` 2026.4 | 7 of 18 |
| `media-sound/easyeffects` 8.3.0 | 23 of 224 |
| `media-video/obs-studio` 33.0.2 | 24 of 269 |
| `net-misc/freerdp` 3.32.1 | 4 of 49 |
| `sys-block/partitionmanager` 26.08.3 | 12 of 45 |
| `x11-misc/xsettingsd` 1.0.4 | 5 of 8 |

## Leave these alone

They didn't pass the comparison.

| Package | Compiles with a PCH | Why |
|---|---|---|
| `dev-qt/qtquick3d` 6.12.1 | 10 of 166 | After the build, more sources qualify than before it, so the check of the calls can't be made. Only 10 compiles would gain. |
| `kde-apps/gwenview` 26.08.3 | 109 of 183 | `libgwenviewlib.so` changes. Sources that only declare `class QUrl;` see the whole class through the PCH, and Qt then stores more about it. |
| `kde-apps/kate` 26.08.3 | 46 of 60 | One source gets an extra function that nothing calls. The files are identical. |
| `kde-apps/kate-addons` 26.08.3 | 167 of 287 | The same source as in `kate`. The files are identical. |
| `kde-apps/kate-lib` 26.08.3 | 46 of 56 | The same source as in `kate`. The files are identical. |
| `kde-apps/kdenlive` 26.12.0-r1 | 153 of 387 | Clang writes the names of some template functions differently. The files are identical. |
| `kde-frameworks/kio` 6.32.0-r1 | 121 of 272 | `libKF6KIOCore.so` and `libKF6KIOFileWidgets.so` change, for the same reason as in `gwenview`. |
| `kde-misc/kdeconnect` 26.08.3-r1 | 31 of 279 | Its build doesn't declare all dependencies and compiles files again while installing, with `hemod` a few more than without. The files are identical. |
| `kde-plasma/plasma-desktop` 6.7.6 | 60 of 520 | Four or more sources for X11 don't compile with the PCH and have to be repeated without it. |
| `kde-plasma/plasma-nm` 6.7.6 | 36 of 178 | As in `kdenlive`. The files are identical. |
| `media-gfx/digikam` 9.1.0 | 1046 of 2361 | `libdigikamcore.so` changes, because of one of its 1,046 compiles with a PCH. The reason is the same as in `gwenview`, with `class QGraphicsSceneContextMenuEvent;`. |
| `media-gfx/hugin` 2026.0.0 | 5 of 224 | Doesn't build with Clang, with or without `hemod`. |
| `media-libs/taglib` 2.3.2-r1 | 26 of 148 | `libtag.so` changes. `stream << ' '` calls the standard library's operator instead of `taglib`'s own. |
| `sci-libs/hdf5` 2.2.0 | 31 of 32 | Writes the compiler's name into an installed file, and `hemocc++` isn't `clang++`. The PCH itself changes nothing. |

## No precompiled header

`hemod` finds nothing to share in these, or can't do it safely.

`app-arch/snappy` 1.2.2-r1, `app-arch/zstd` 1.6.0, `app-crypt/qca` 2.3.12, `app-emulation/spice` 0.16.0-r1, `app-text/poppler` 26.09.0, `dev-cpp/abseil-cpp` 20250814.1, `dev-cpp/ada` 4.0.0, `dev-cpp/atkmm` 2.28.4, `dev-cpp/cairomm` 1.14.5, `dev-cpp/clucene` 2.3.3.4-r11, `dev-cpp/glibmm` 2.66.8-r1, `dev-cpp/gpgmepp` 2.2.0, `dev-cpp/gtkmm` 3.24.11, `dev-cpp/highway` 1.4.0, `dev-cpp/pangomm` 2.46.5, `dev-cpp/simdutf` 9.3.3, `dev-cpp/tbb` 2022.1.0, `dev-libs/appstream` 1.0.6, `dev-libs/flatbuffers` 25.12.19, `dev-libs/imath` 3.1.12-r1, `dev-libs/inih` 62, `dev-libs/jsoncpp` 1.9.8, `dev-libs/libfmt` 12.1.0, `dev-libs/libical` 3.0.20-r2, `dev-libs/libportal` 0.9.1, `dev-libs/libsigc++` 2.12.1, `dev-libs/qcoro` 0.13.0, `dev-libs/qr-code-generator` 1.8.0-r1, `dev-libs/qtkeychain` 0.18.0, `dev-libs/simdjson` 5.4.1, `dev-libs/spdlog` 1.17.0, `dev-libs/tinyxml2` 11.0.0, `dev-libs/xerces-c` 3.3.0-r1, `dev-qt/qt5compat` 6.12.1, `dev-qt/qtbase` 6.12.1-r3, `dev-qt/qtconnectivity` 6.12.1, `dev-qt/qtdeclarative` 6.12.1, `dev-qt/qtgraphs` 6.12.1, `dev-qt/qtimageformats` 6.12.1, `dev-qt/qtlocation` 6.12.1, `dev-qt/qtnetworkauth` 6.12.1, `dev-qt/qtquicktimeline` 6.12.1, `dev-qt/qtscxml` 6.12.1, `dev-qt/qtshadertools` 6.12.1, `dev-qt/qtspeech` 6.12.1, `dev-qt/qtsvg` 6.12.1, `dev-qt/qtwebchannel` 6.12.1, `dev-qt/qtwebengine` 6.140.1, `dev-util/glslang` 1.4.363.0, `dev-util/rocm-smi` 7.2.0, `dev-util/spirv-tools` 1.4.363.0, `dev-util/vulkan-tools` 1.4.363.0, `gui-apps/xwaylandvideobridge` 0.5.3, `gui-libs/kddockwidgets` 2.5.1, `gui-wm/gamescope` 3.17.4, `kde-apps/ffmpegthumbs` 26.08.3, `kde-apps/kdialog` 26.08.3, `kde-apps/libkexiv2` 26.08.3, `kde-frameworks/frameworkintegration` 6.32.0, `kde-frameworks/kcrash` 6.32.0, `kde-frameworks/kdbusaddons` 6.32.0, `kde-frameworks/kded` 6.32.0, `kde-frameworks/kdesu` 6.32.0, `kde-frameworks/kdoctools` 6.32.0, `kde-frameworks/kglobalaccel` 6.32.0, `kde-frameworks/ki18n` 6.32.0-r1, `kde-frameworks/kidletime` 6.32.0, `kde-frameworks/kpackage` 6.32.0, `kde-frameworks/kpty` 6.32.0, `kde-frameworks/kwallet` 6.32.0, `kde-frameworks/kwallet-runtime` 6.32.0, `kde-frameworks/networkmanager-qt` 6.32.0, `kde-frameworks/qqc2-desktop-style` 6.32.0, `kde-misc/kio-fuse` 5.1.1, `kde-plasma/flatpak-kcm` 6.7.6, `kde-plasma/kde-cli-tools` 6.7.6, `kde-plasma/kdesu-gui` 6.7.6, `kde-plasma/knighttime` 6.7.6, `kde-plasma/kpipewire` 6.7.6, `kde-plasma/kscreen` 6.7.6, `kde-plasma/ksshaskpass` 6.7.6, `kde-plasma/kwrited` 6.7.6, `kde-plasma/layer-shell-qt` 6.7.6, `kde-plasma/milou` 6.7.6, `kde-plasma/plasma-activities` 6.7.6, `kde-plasma/plasma-thunderbolt` 6.7.6, `kde-plasma/plasma-welcome` 6.7.6, `kde-plasma/plymouth-kcm` 6.7.6, `kde-plasma/polkit-kde-agent` 6.7.6, `kde-plasma/qqc2-breeze-style` 6.7.6, `kde-plasma/sddm-kcm` 6.7.6, `llvm-core/clang` 22.1.8, `llvm-core/lld` 23.1.6, `llvm-core/llvm` 22.1.8, `llvm-core/llvm` 23.1.6, `llvm-runtimes/compiler-rt-sanitizers` 22.1.8, `llvm-runtimes/compiler-rt-sanitizers` 23.1.6, `media-gfx/enblend` 4.2.0_p20240424-r1, `media-gfx/exiv2` 0.28.9, `media-gfx/gimp` 3.2.8, `media-gfx/graphite2` 1.3.14_p20210810-r5, `media-gfx/kio-ps-thumbnailer` 26.08.3, `media-gfx/kio-raw-thumbnailer` 26.08.3, `media-libs/assimp` 6.0.2, `media-libs/gexiv2` 0.14.7-r2, `media-libs/gst-plugins-bad` 1.26.11, `media-libs/imgui` 1.91.6-r2, `media-libs/implot` 0.16-r4, `media-libs/ksanecore` 26.08.3, `media-libs/lensfun` 0.3.4-r1, `media-libs/libaom` 3.14.1, `media-libs/libde265` 1.1.3, `media-libs/libheif` 1.23.7, `media-libs/libjxl` 0.13.0, `media-libs/libplacebo` 7.387.0, `media-libs/libv4l` 1.32.0-r1, `media-libs/mesa` 26.2.7, `media-libs/opencv` 4.12.0-r1, `media-libs/openexr` 3.3.3, `media-libs/portsmf` 239-r1, `media-libs/pulseaudio-qt` 1.9.0, `media-libs/rubberband` 4.0.0-r1, `media-libs/suil` 0.10.22-r2, `media-libs/vigra` 1.12.2, `media-libs/webrtc-audio-processing` 2.1, `media-libs/x265` 4.3, `media-plugins/calf` 0.90.8, `media-plugins/frei0r-plugins` 2.4.1-r1, `media-plugins/mda-lv2` 1.2.10-r1, `media-sound/audacity` 3.7.7, `media-sound/fluidsynth` 2.6.4, `sci-libs/flann` 1.9.2_p20221027-r2, `sys-auth/polkit-qt` 0.201.1, `sys-process/btop` 1.4.7, `x11-libs/vte` 0.84.1, `x11-misc/shared-mime-info` 2.5.1.
