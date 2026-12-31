//! The planner in a small world of its own, where every program and every file can fail.

use super::graph::Why;
use super::index::{allowance, most_groups};
use super::plan::{plan, Args, PlanError, Report};
use super::record::Lock;
use super::system::{Answer, Request, Stat, System};
use super::{parent, IoError};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

/// What a fake program does when its command line contains `has`.
#[derive(Clone, Default)]
pub struct Rule {
    has: String,
    fails: bool,
    out: String,
    err: String,
    /// Bytes to write to the file named by the last argument, as Clang does.
    writes: usize,
    /// What to write to the file after `-MF`.
    lists: String,
}

/// What goes wrong with the disk. Each number says at which use, from 1 on.
#[derive(Clone, Copy, Default)]
struct Faults {
    write: usize,
    short_write: usize,
    /// Finding, creating, renaming, listing or removing a file.
    name: usize,
    read: usize,
    /// Free bytes, if limited.
    space: Option<usize>,
}

/// Files, directories and links to them, by path.
#[derive(Clone)]
enum File {
    Data(Vec<u8>),
    Dir,
}

#[derive(Default)]
struct Disk {
    files: BTreeMap<String, File>,
    faults: Faults,
    writes: usize,
    names: usize,
    reads: usize,
}

pub struct World {
    rules: Vec<Rule>,
    disk: Mutex<Disk>,
    calls: Mutex<Vec<String>>,
}

type Io<T> = Result<T, IoError>;

fn is_due(count: &mut usize, at: usize) -> bool {
    *count += 1;
    *count == at
}

impl Disk {
    fn name(&mut self, path: &str) -> Io<()> {
        if is_due(&mut self.names, self.faults.name) { Err(IoError::new(path, "Input/output error")) } else { Ok(()) }
    }

    /// Writes in pieces of at most 64 bytes, so that a file can also be cut short.
    fn write(&mut self, path: &str, data: &[u8]) -> Io<()> {
        self.name(path)?;
        if !matches!(self.files.get(parent(path)), Some(File::Dir)) || matches!(self.files.get(path), Some(File::Dir)) {
            return Err(IoError::new(path, "No such file or directory"));
        }
        self.files.insert(path.into(), File::Data(Vec::new()));
        let mut pieces: Vec<&[u8]> = data.chunks(data.len().div_ceil(16).max(64)).collect();
        while let Some(piece) = (!pieces.is_empty()).then(|| pieces.remove(0)) {
            if is_due(&mut self.writes, self.faults.write) {
                return Err(IoError::new(path, "Input/output error"));
            }
            let n = if self.writes == self.faults.short_write { piece.len() / 2 } else { piece.len() };
            let n = n.min(self.faults.space.unwrap_or(n));
            if let Some(space) = &mut self.faults.space {
                *space -= n;
            }
            if let Some(File::Data(d)) = self.files.get_mut(path) {
                d.extend(&piece[..n]);
            }
            if n < piece.len() {
                return Err(IoError::new(path, "No space left on device"));
            }
        }
        Ok(())
    }

    fn remove(&mut self, path: &str) {
        if self.name(path).is_ok() {
            if let (Some(File::Data(d)), Some(space)) = (self.files.remove(path), &mut self.faults.space) {
                *space += d.len();
            }
        }
    }
}

impl World {
    pub fn put(&self, path: &str, text: &str) {
        let mut d = self.disk.lock().unwrap();
        let mut dir = parent(path);
        while d.files.insert(dir.into(), File::Dir).is_none() && dir != "/" {
            dir = parent(dir);
        }
        d.files.insert(path.into(), File::Data(text.into()));
    }

    fn make_dir(&self, path: &str) {
        self.disk.lock().unwrap().files.insert(path.into(), File::Dir);
    }

    fn text(&self, path: &str) -> Option<String> {
        match self.disk.lock().unwrap().files.get(path)? {
            File::Data(d) => Some(String::from_utf8(d.clone()).unwrap()),
            File::Dir => None,
        }
    }

    fn size(&self, path: &str) -> Option<usize> {
        match self.disk.lock().unwrap().files.get(path)? {
            File::Data(d) => Some(d.len()),
            File::Dir => None,
        }
    }

    /// The files in a directory, with their sizes.
    fn listed(&self, dir: &str) -> String {
        let all: Vec<String> = self.list(dir).iter().map(|f| format!("{f}:{}", self.size(&format!("{dir}/{f}")).unwrap())).collect();
        all.join(" ")
    }
}

impl System for World {
    fn run(&self, r: &Request) -> Io<Answer> {
        let line = r.argv.join(" ");
        self.calls.lock().unwrap().push(format!("{}: {line}", r.cwd));
        let rule = self.rules.iter().find(|rule| line.contains(&rule.has)).ok_or_else(|| IoError::new(&r.argv[0], "No such file or directory"))?;
        let mut ok = !rule.fails;
        let mut d = self.disk.lock().unwrap();
        // A full or broken disk makes Clang fail, and may leave part of the file.
        if rule.writes > 0 {
            ok &= d.write(r.argv.last().unwrap(), &vec![7; rule.writes]).is_ok();
        }
        if let Some(at) = r.argv.iter().position(|a| a == "-MF") {
            ok &= d.write(&r.argv[at + 1], rule.lists.as_bytes()).is_ok();
        }
        Ok(Answer { ok, out: rule.out.clone().into(), err: rule.err.clone().into() })
    }

    /// One after the other, so that a fault is always at the same place.
    fn run_all(&self, all: &[Request], _: usize) -> Io<Vec<Answer>> {
        all.iter().map(|r| self.run(r)).collect()
    }

    fn read(&self, path: &str) -> Io<Vec<u8>> {
        let d = &mut *self.disk.lock().unwrap();
        d.name(path)?;
        match d.files.get(path) {
            Some(File::Data(_)) if is_due(&mut d.reads, d.faults.read) => Err(IoError::new(path, "Input/output error")),
            Some(File::Data(data)) => Ok(data.clone()),
            Some(File::Dir) => Err(IoError::new(path, "Is a directory")),
            None => Err(IoError::new(path, "No such file or directory")),
        }
    }

    fn write(&self, path: &str, data: &[u8], _: u32) -> Io<()> {
        let d = &mut *self.disk.lock().unwrap();
        let part = format!("{path}.1.part");
        let done = d.write(&part, data).and_then(|()| d.name(path));
        match d.files.remove(&part) {
            Some(file) if done.is_ok() => drop(d.files.insert(path.into(), file)),
            _ => {}
        }
        done
    }

    fn remove(&self, path: &str) {
        self.disk.lock().unwrap().remove(path);
    }

    fn stat(&self, path: &str) -> Io<Option<Stat>> {
        let mut d = self.disk.lock().unwrap();
        d.name(path)?;
        Ok(d.files.get(path).map(|f| match f {
            File::Data(data) => Stat { is_dir: false, len: data.len() as u64 },
            File::Dir => Stat { is_dir: true, len: 0 },
        }))
    }

    fn list(&self, dir: &str) -> Vec<String> {
        let mut d = self.disk.lock().unwrap();
        if d.name(dir).is_err() {
            return Vec::new();
        }
        d.files.keys().filter(|p| parent(p) == dir && *p != "/").map(|p| super::base(p).to_string()).collect()
    }

    fn resolve(&self, path: &str) -> String {
        path.into()
    }
}

const PCH_SIZE: usize = 3000;
const NAMES: [&str; 7] = ["a", "b", "c", "d", "e", "f", "alone"];
const CC1: &str = "clang version 23.1.6\nTarget: x86_64-pc-linux-gnu\n \"/llvm/clang-23\" \"-cc1\" \"-O2\" \"-source-date-epoch\" \"5\" \"-I\" \"/w/src\" \"-o\" \"/dev/null\" \"-x\" \"c++\" \"/dev/null\"\n";
const LIST: &str = "/shm/hemod-1/K1.pch: /t/headers/K1.h /i/QList /i/q.h \\\n  /i/QString /etc/forced.h\n";
/// The record of the plan below, with checksums from another program.
const RECORD: &str = "\
lock       2
compiler   clang version 23.1.6
program    aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa /llvm/clang-23
program    bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb /llvm/lib/libclang-cpp.so.23.1
pch        6 sources, 2 headers, 4 files
args       -cc1 -O2 -I WORK/src -x c++
header     QList
header     QString
source     1111111111111111111111111111111111111111111111111111111111111111 WORK/src/a.cpp
source     2222222222222222222222222222222222222222222222222222222222222222 WORK/src/b.cpp
source     3333333333333333333333333333333333333333333333333333333333333333 WORK/src/c.cpp
source     4444444444444444444444444444444444444444444444444444444444444444 WORK/src/d.cpp
source     5555555555555555555555555555555555555555555555555555555555555555 WORK/src/e.cpp
source     6666666666666666666666666666666666666666666666666666666666666666 WORK/src/f.cpp
file       e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855 /etc/forced.h
file       2f3884745b2f399d2a9824808c733f0cde408b6c8fa8d2090d67c44f1e132b73 /i/QList
file       2f3884745b2f399d2a9824808c733f0cde408b6c8fa8d2090d67c44f1e132b73 /i/QString
file       d1a9c85e96e72e5a8fbb10342f7cb9b0314667412b8231b0f0139467da5d0618 /i/q.h
read       e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855 /i/more.h
read       b88e48bf4435f92091b384b3137e6ba0489c3521a639ede3c8f621e26787795b WORK/b/config-x.h
read       bccb4caecb63dc7ab666d6166a8cc0dd0e6a8fcd7aa9fd06381226aa13174578 WORK/src/a.cpp
read       bccb4caecb63dc7ab666d6166a8cc0dd0e6a8fcd7aa9fd06381226aa13174578 WORK/src/b.cpp
read       bccb4caecb63dc7ab666d6166a8cc0dd0e6a8fcd7aa9fd06381226aa13174578 WORK/src/c.cpp
read       bccb4caecb63dc7ab666d6166a8cc0dd0e6a8fcd7aa9fd06381226aa13174578 WORK/src/d.cpp
read       bccb4caecb63dc7ab666d6166a8cc0dd0e6a8fcd7aa9fd06381226aa13174578 WORK/src/e.cpp
read       bccb4caecb63dc7ab666d6166a8cc0dd0e6a8fcd7aa9fd06381226aa13174578 WORK/src/f.cpp
made       eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee WORK/b/not-there.h
made       dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd WORK/b/x_autogen/ui_x.h
end        27
";

fn sum_of(c: char) -> String {
    c.to_string().repeat(64)
}

fn command(name: &str) -> String {
    format!(r#"{{"directory": "/w/b", "command": "/bin/hemocc++ -O2 -I/w/src -o {name}.o -c /w/src/{name}.cpp", "output": "{name}.o"}}"#)
}

/// What `hemod-key --reads` says about these sources: two files that are there before the
/// build, two that it makes, and one from outside.
fn reads_text() -> String {
    NAMES[..6].iter().zip('1'..).map(|(n, sum)| {
        format!("{}\n- /i/more.h\n{} WORK/b/x_autogen/ui_x.h\n{} WORK/b/not-there.h\n", sum_of(sum), sum_of('d'), sum_of('e'))
            + &format!("b88e48bf4435f92091b384b3137e6ba0489c3521a639ede3c8f621e26787795b WORK/b/config-x.h\nbccb4caecb63dc7ab666d6166a8cc0dd0e6a8fcd7aa9fd06381226aa13174578 WORK/src/{n}.cpp\n")
    }).collect()
}

/// A program that answers, one that fails, and one that writes a file.
fn says(has: &str, out: &str, err: &str) -> Rule {
    Rule { has: has.into(), out: out.into(), err: err.into(), ..Rule::default() }
}

fn fails(has: &str, err: &str) -> Rule {
    Rule { fails: true, ..says(has, "", err) }
}

fn makes(has: &str, writes: usize, lists: &str) -> Rule {
    Rule { writes, lists: lists.into(), ..says(has, "", "") }
}

/// Six sources with one key, and one that has its own.
fn rules() -> Vec<Rule> {
    let db: Vec<String> = NAMES.iter().map(|n| command(n)).collect();
    let keys: String = NAMES.iter().map(|n| format!("{}\t/w/src/{n}.cpp\n", if *n == "alone" { "K2" } else { "K1" })).collect();
    vec![
        says("ninja -t compdb", &format!("[{}]", db.join(",")), ""),
        says("ninja -t targets all", "a.o: CXX\n", ""),
        says("/bin/hemod-key --batch", &keys, ""),
        says("/bin/hemod-key --flags", "-O2\0-I/w/src\0", ""),
        says("/bin/hemod-key --reads /w /w /built", &reads_text(), ""),
        says("-###", "", CC1),
        says("ldd /llvm/clang-23", "\tlibclang-cpp.so.23.1 => /llvm/bin/../lib/libclang-cpp.so.23.1 (0x1)\n\tlibc.so.6 => /lib/libc.so.6 (0x2)\n", ""),
        says(SUMS, &format!("{}  /llvm/clang-23\n{}  /llvm/lib/libclang-cpp.so.23.1\n", sum_of('a'), sum_of('b')), ""),
        says("-fshow-skipped-includes", "", ". /i/QList\n.. /i/q.h\n. /i/QString\n.. /i/q.h\n"),
        says("-E -P", "\n", ""),
        says("touch -d @1 -- /t/headers/K1.h", "", ""),
        makes("-fno-pch-timestamp", PCH_SIZE, LIST),
        makes(WITH_PCH, 90, ""),
        makes("-c /t/headers/K1.empty.cpp", 90, ""),
    ]
}

const SUMS: &str = "sha256sum -- /llvm/clang-23 /llvm/lib/libclang-cpp.so.23.1";
const WITH_PCH: &str = "-include-pch /shm/hemod-1/K1.pch -c /t/headers/K1.empty.cpp";

fn args() -> Args {
    Args { dir: "/shm/hemod-1".into(), headers: "/t/headers".into(), work: "/w".into(), build_dirs: vec!["/w/b".into()], jobs: 4, no_record: true, ..Args::default() }
}

fn writing() -> Args {
    Args { no_record: false, write_record: Some("/t/record".into()), deps: Some("/t/deps".into()), built: Some("/built".into()), ..args() }
}

fn checking() -> Args {
    Args { no_record: false, record: Some("/t/record".into()), ..args() }
}

/// The files the planner expects, 64 GB of memory, and these programs before the others.
pub fn world(first: &[Rule]) -> World {
    let w = World { rules: first.iter().cloned().chain(rules()).collect(), disk: Mutex::default(), calls: Mutex::default() };
    w.put("/proc/meminfo", "MemTotal:       64000000 kB\nMemFree: 1 kB\n");
    w.put("/i/QList", "#include \"q.h\"\n");
    w.put("/i/QString", "#include \"q.h\"\n");
    w.put("/i/q.h", "#ifdef MARK\n#endif\n");
    NAMES.iter().for_each(|n| w.put(&format!("/w/src/{n}.cpp"), "#include <QList>\n#include <QString>\n"));
    w.put("/w/src/clash.h", "#define MARK\n");
    w.put("/etc/forced.h", "");
    w.put("/i/more.h", "");
    w.put("/etc/cmake", "");
    w.put("/w/b/config-x.h", "char dir[] = \"/w/src\";\n");
    // CMake's own step reads all sources, too, and "a.cpp" is also compiled for a target without a PCH.
    let mut deps = "build-dir /w/b\nx_autogen/timestamp: #deps 9, deps mtime 1 (VALID)\n    /w/src/a.cpp\n    /w/src/b.cpp\n    /etc/cmake\n\nother/a.o: #deps 2, deps mtime 1 (VALID)\n    /w/src/a.cpp\n    /etc/cmake\n\n".to_string();
    for n in NAMES {
        deps += &format!("{n}.o: #deps 9, deps mtime 1 (VALID)\n    /w/src/{n}.cpp\n    /i/QList\n    /i/more.h\n    config-x.h\n    x_autogen/ui_x.h\n    /w/b/not-there.h\n\n");
    }
    w.put("/t/deps", &deps);
    ["/shm", "/shm/hemod-1", "/t/headers"].iter().for_each(|d| w.make_dir(d));
    w
}

fn why(r: &Report) -> String {
    r.why.0.iter().map(|(why, n)| format!("{n} {why}")).collect::<BTreeSet<_>>().into_iter().collect::<Vec<_>>().join(", ")
}

fn index_of(names: &[&str], sum: impl Fn(usize) -> String) -> String {
    let lines: String = names.iter().enumerate().map(|(i, n)| format!("K1\t/w/src/{n}.cpp\t{}\n", sum(i))).collect();
    format!("hemod-index-2\nwork\t/w\t/w\n{lines}")
}

#[test]
fn a_whole_plan() {
    let w = world(&[]);
    w.put("/w/src/f.cpp", "#include \"clash.h\"\n#include <QList>\n");
    let r = plan(&args(), &w).unwrap();
    assert_eq!((r.compiles, r.planned, r.pchs, r.bytes), (7, 5, 1, PCH_SIZE as u64));
    assert_eq!(why(&r), "1 a project header sets a macro that the PCH's headers use, 1 too few similar compiles");
    assert_eq!(w.text("/shm/hemod-1/index").unwrap(), index_of(&NAMES[..5], |_| "-".into()));
    assert_eq!(w.listed("/shm/hemod-1"), "K1.pch:3000 index:115");
    // The umbrella header has to outlive the PCH directory. The probes are gone.
    assert_eq!(w.text("/t/headers/K1.h").unwrap(), "#include <QList>\n#include <QString>\n");
    assert_eq!(w.list("/t/headers"), ["K1.h"]);
    let calls = w.calls.lock().unwrap();
    assert_eq!(calls[0], "/w/b: ninja -t compdb");
    assert_eq!(calls[calls.len() - 3], "/w/b: /bin/hemocc++ -O2 -I/w/src -Xclang -fno-pch-timestamp -c -x c++-header /t/headers/K1.h -o /shm/hemod-1/K1.pch");
    assert!(calls.iter().any(|c| c.starts_with("/w/b: /bin/hemocc++ -O2 -w -E -P"))); // without the project's directory
}

#[test]
fn a_source_that_two_targets_compile_with_the_same_flags_counts_twice() {
    let keys = "K1\t/w/src/a.cpp\nK1\t/w/src/b.cpp\nK1\t/w/src/c.cpp\nK1\t/w/src/d.cpp\nK1\t/w/src/d.cpp\nK2\t/w/src/f.cpp\nK2\t/w/src/alone.cpp\n";
    let w = world(&[says("--batch", keys, "")]);
    let r = plan(&args(), &w).unwrap();
    assert_eq!((r.compiles, r.planned), (7, 5));
    assert_eq!(w.text("/shm/hemod-1/index").unwrap(), index_of(&NAMES[..4], |_| "-".into()));
}

#[test]
fn every_program_can_fail() {
    let all = "6 K1.pch:3000 index:133";
    let cases = [
        (says("nothing", "", ""), all),
        (fails("compdb", ""), "0 "),
        (says("compdb", "not json", ""), "0 "),
        (says("compdb", "[]", ""), "0 "),
        (fails("targets", ""), "0 "),
        (fails("--batch", ""), "key "),
        (says("--batch", "K1\t/w/src/a.cpp\n", ""), "key "),
        (fails("--flags", ""), "key "),
        (says("--flags", "-O2\0-ggdb3\0", ""), "0 "), // debug info
        (says("--flags", "-O2\0-g0\0", ""), all),
        (fails("-H", "x: error: no\n"), "0 "),
        (fails("-E -P", ""), "0 "),
        (says("-E -P", "int x;\nhemod_assertions\n", ""), "0 "),
        (Rule { fails: true, ..says("K1.rare.h", "", "x: error: no\n") }, all),
        (fails("touch", ""), "io "),
        (Rule { writes: 10, ..fails("-fno-pch-timestamp", "") }, "0 "), // half a PCH is removed
        (says("-fno-pch-timestamp", "", ""), "0 "),                     // says it worked, but wrote nothing
        (makes("-include-pch", 91, ""), "0 "),                          // the PCH adds code
        (Rule { writes: 90, ..fails("-include-pch", "") }, "0 "),
        (fails("-O2 -I/w/src -w -c", ""), "0 "),
        (says("targets", "../src/a.cpp: X\n", ""), "5 K1.pch:3000 index:115"), // the build makes a.cpp
        (says("-E -P", "hemod_missing \"QList\"\n", ""), "0 "),                // every source needs it
    ];
    let outcome = |w: &World| {
        let planned = match plan(&args(), w) {
            Ok(r) => r.planned.to_string(),
            Err(PlanError::Io(_)) => "io".into(),
            Err(PlanError::Key(_)) => "key".into(),
            Err(e) => e.to_string(),
        };
        format!("{planned} {}", w.listed("/shm/hemod-1"))
    };
    for (rule, expected) in cases {
        assert_eq!(outcome(&world(std::slice::from_ref(&rule))), expected, "{}", rule.has);
    }
    let mut w = world(&[]);
    w.rules.retain(|r| !r.has.contains("--batch")); // no such program
    assert_eq!(outcome(&w), "io ");
}

#[test]
fn one_file_can_change_the_plan() {
    let few = "1 too few similar compiles";
    let clash = "a project header sets a macro that the PCH's headers use";
    let cases = [
        ("/w/src/f.cpp", "#include <QList>\n#ifdef MAX\n#endif\n", format!("6 {few}")), // no one sets it
        ("/w/src/f.cpp", "#ifdef A\n#include \"clash.h\"\n#endif\n#include <QList>\n", format!("5 1 {clash}, {few}")),
        ("/w/src/f.cpp", "#include <QString>\n#ifndef LIST_MAX\n#endif\n", format!("5 1 tests a macro that only the PCH's headers set, {few}")),
        ("/w/src/f.cpp", "#include <QList>\n#ifndef LIST_MAX\n#endif\n", format!("6 {few}")), // it includes the header that sets it
        ("/w/src/f.cpp", "#include <QList>\n#ifndef SHARED\n#endif\n", format!("6 {few}")),
        ("/w/src/f.cpp", "#include <other>\n", format!("5 1 shares no header with the PCH, {few}")),
        ("/i/q.h", "#define SHARED\nchar t[] = __TIME__;\n", format!("0 {few}, 6 {clash}")),
    ];
    for (path, text, expected) in cases {
        let w = world(&[]);
        w.put("/i/QList", "#include \"q.h\"\n#define LIST_MAX 3\n");
        w.put("/i/q.h", "#define SHARED\n#ifdef MARK\n#endif\n");
        w.put(path, text);
        let r = plan(&args(), &w).unwrap();
        assert_eq!(format!("{} {}", r.planned, why(&r)), expected);
    }
    let w = world(&[]);
    w.remove("/i/q.h"); // a header that can't be read could contain anything
    assert_eq!(plan(&args(), &w).unwrap().planned, 0);
}

#[test]
fn what_is_refused() {
    let w = world(&[]);
    let relative = Args { build_dirs: vec!["/w/b".into(), "b".into()], ..args() };
    assert_eq!(plan(&relative, &w).err(), Some(PlanError::Relative("b".into())));
    // Exactly one way to handle records.
    for a in [Args { no_record: false, ..args() }, Args { no_record: true, ..checking() }, Args { deps: None, ..writing() }, Args { built: None, ..writing() }] {
        assert_eq!(plan(&a, &w).err(), Some(PlanError::NoRecord));
    }
    assert!(w.calls.lock().unwrap().is_empty());
}

#[test]
fn memory_is_limited_and_other_builds_count() {
    let w = world(&[]);
    w.put("/proc/meminfo", "MemTotal: 200000 kB\n"); // a quarter of this isn't enough for one PCH
    assert_eq!(plan(&args(), &w).unwrap().planned, 0);
    assert_eq!(w.listed("/shm/hemod-1"), "");
    assert_eq!(allowance(&w, "/shm/hemod-1"), 51_200_000);
    ["/shm/hemod-1/x", "/shm/hemod-2/x", "/shm/other/x"].iter().for_each(|f| w.put(f, &"x".repeat(1000)));
    assert_eq!(allowance(&w, "/shm/hemod-1"), 51_199_000);
    w.put("/proc/meminfo", "nonsense\n");
    assert_eq!(allowance(&w, "/shm/hemod-1"), 0);
    assert_eq!([most_groups(16_000_000_000, 4), most_groups(130_000_000, 32), most_groups(16_000_000_000, 500)], [4, 2, 32]);
    // Room for one typical PCH, but this one takes more than all of it.
    let w = world(&[makes("-fno-pch-timestamp", 66_000_000, "")]);
    w.put("/proc/meminfo", "MemTotal: 257000 kB\n");
    assert!(allowance(&w, "/shm/hemod-1") < 66_000_000);
    assert_eq!(plan(&args(), &w).unwrap().planned, 0);
    assert_eq!(w.listed("/shm/hemod-1"), "");
}

/// Runs a plan with a fault. Whatever happens, an index must be complete and must only name
/// PCHs that are complete too. True if everything was planned.
fn survives(a: &Args, faults: Faults) -> bool {
    let w = world(&[]);
    if a.record.is_some() {
        w.put("/t/record", RECORD);
    }
    w.disk.lock().unwrap().faults = faults;
    let planned = plan(a, &w).map_or(0, |r| r.planned);
    w.disk.lock().unwrap().faults = Faults::default();
    if let Some(index) = w.text("/shm/hemod-1/index") {
        let sums = |i| if a.no_record { "-".into() } else { sum_of(char::from(b'1' + i as u8)) };
        assert!(planned > 0 && index.lines().count() == planned + 2);
        assert!(planned < 6 || index == index_of(&NAMES[..6], sums), "{index}");
        assert!(a.no_record || w.text("/shm/hemod-1/K1.pch.d").unwrap() == LIST);
        assert_eq!(w.size("/shm/hemod-1/K1.pch"), Some(PCH_SIZE));
    } else {
        assert_eq!(planned, 0);
    }
    // The same for a record.
    if a.write_record.is_some() {
        let text = w.text("/t/record");
        assert!(planned == 0 || text.is_some());
        if let Some(text) = text {
            assert!(Lock::parse(&text).unwrap().pchs.iter().all(|p| p.unused.is_empty()));
            assert!(planned != 6 || text == RECORD);
        }
    }
    planned == 6
}

#[test]
fn a_disk_error_at_any_point() {
    for mode in [args(), writing(), checking()] {
        let kinds: [fn(usize) -> Faults; 4] = [
            |write| Faults { write, ..Faults::default() },
            |short_write| Faults { short_write, ..Faults::default() },
            |name| Faults { name, ..Faults::default() },
            |read| Faults { read, ..Faults::default() },
        ];
        for faults in kinds {
            let failed = (1..300).filter(|k| !survives(&mode, faults(*k))).count();
            assert!(failed > 0 && failed < 299, "{failed}");
            assert!(survives(&mode, faults(299))); // that is past the end
        }
    }
}

#[test]
fn a_full_disk_at_any_size() {
    for mode in [args(), writing(), checking()] {
        let worked = (0..300).filter(|n| survives(&mode, Faults { space: Some(n * 32), ..Faults::default() })).count();
        assert!(worked > 0 && worked < 300, "{worked}");
    }
}

#[test]
fn the_summary() {
    let mut r = Report { compiles: 3, planned: 2, pchs: 1, bytes: 36_000_000, why: Why::default(), ..Report::default() };
    r.why.note("generated file", 1);
    r.groups.push("K: x".into());
    assert_eq!(r.show(12), "2 of 3 C++ compiles can use a PCH (PCHs: 1, 36 MB, 12 ms)\n  not: 1, generated file\n  K: x\n");
    r.stale = (0..8).map(|i| i.to_string()).collect();
    assert_eq!(r.show(1).lines().take(8).last(), Some("  stale: and 2 more differences"));
}

#[test]
fn writing_a_record_and_planning_with_it() {
    let files = format!("K1.pch:{PCH_SIZE} K1.pch.d:{} index:511", LIST.len());
    let w = world(&[]);
    assert_eq!(plan(&writing(), &w).unwrap().planned, 6);
    assert_eq!(w.text("/t/record").unwrap(), RECORD);
    assert_eq!(w.listed("/shm/hemod-1"), files);
    let w = world(&[]);
    w.put("/t/record", RECORD);
    let r = plan(&checking(), &w).unwrap();
    assert!(r.planned == 6 && r.stale.is_empty());
    assert_eq!(w.listed("/shm/hemod-1"), files);
}

/// No record and no index, for this reason.
fn writes_nothing(w: &World, why: &str) {
    match plan(&writing(), w) {
        Err(PlanError::Record(got)) => assert!(got.starts_with(why), "{got}"),
        _ => panic!("no error, but should be: {why}"),
    }
    assert!(w.text("/t/record").is_none() && w.text("/shm/hemod-1/index").is_none());
}

#[test]
fn a_record_needs_the_list_of_what_was_read() {
    for deps in ["build-dir /w/b\n", "build-dir /other\na.o: #deps 1, deps mtime 1 (VALID)\n    /w/src/a.cpp\n", ""] {
        let w = world(&[]);
        w.put("/t/deps", deps);
        writes_nothing(&w, "--deps doesn't say what /w/b: a.o reads");
    }
    let w = world(&[]);
    w.put("/proc/meminfo", "MemTotal: 200000 kB\n"); // a record with fewer PCHs would be wrong for a larger machine
    writes_nothing(&w, "not enough memory for all PCHs");
}

#[test]
fn anything_that_is_not_as_in_the_record() {
    let source1 = format!("source     {}", sum_of('1'));
    // A program that says something else, or a file with other contents, and the reason.
    let programs = [
        (says("-###", "", &CC1.replace("23.1.6", "23.1.7")), "Clang is now \"clang version 23.1.7\", and was \"clang version 23.1.6\""),
        (says("sha256sum", &format!("{}  /llvm/clang-23\n{}  /llvm/lib/libclang-cpp.so.23.1\n", sum_of('a'), sum_of('c')), ""), "another build of Clang with the same version (/llvm/lib/libclang-cpp.so.23.1)"),
        (fails("sha256sum", ""), "Clang's own files can't be read"),
        (says("-###", "", &CC1.replace("-O2", "-O3")), "other flags (new: -O3; gone: -O2)"),
        (says("-###", "", &CC1.replace("\"-I\"", "\"-fPIC\" \"-I\"")), "other flags (new: -fPIC)"),
        (makes("c++-header /t/headers/K1.h", PCH_SIZE, "x: /i/QList /i/q.h /i/QString /etc/forced.h /i/more.h\n"), "/i/more.h is new in a PCH"),
        (makes("c++-header /t/headers/K1.h", PCH_SIZE, "x: /i/QList /i/QString /etc/forced.h\n"), "/i/q.h is no longer in a PCH"),
        (says("-fshow-skipped-includes", "", ". /i/QList\n.. /i/q.h\n"), "other headers in a PCH (gone: QString)"),
        (fails("-H", "x: error: no\n"), "no PCH any more for WORK/src/a.cpp, WORK/src/b.cpp, WORK/src/c.cpp, and 3 more"),
    ];
    let record = |old: &str, new: &str| RECORD.replacen(old, new, if old == "args       " || old == "read       " { usize::MAX } else { 1 });
    let files = [
        ("/i/q.h", "#ifdef OTHER\n#endif\n".to_string(), "/i/q.h changed"),
        ("/etc/forced.h", "#define A\n".into(), "/etc/forced.h changed"),
        ("/i/more.h", "int more();\n".into(), "/i/more.h changed"),
        ("/w/b/config-x.h", "char dir[] = \"/w/other\";\n".into(), "WORK/b/config-x.h changed"),
        ("/w/src/a.cpp", "#include <QList>\n#include <QString>\nint more;\n".into(), "WORK/src/a.cpp changed"),
        ("/w/src/a.cpp", "#include <other>\n".into(), "other sources that use a PCH (gone: WORK/src/a.cpp)|WORK/src/a.cpp changed"),
        ("/t/record", String::new(), "the record has no lock"),
        ("/t/record", record("lock       2", "lock       1"), "the record was made by another version of hemod"),
        ("/t/record", record("end        27\n", ""), "the record isn't complete"),
        ("/t/record", record("header     QString\n", ""), "the record isn't complete"),
        ("/t/record", RECORD.repeat(2), "the record isn't complete"),
        ("/t/record", record("pch     ", "junk    "), "line 5 of the record is damaged"),
        ("/t/record", record("args       ", ""), "line 6 of the record is damaged"),
        ("/t/record", record("args       ", "args\u{20AC}\u{20AC}\u{20AC} "), "line 6 of the record is damaged"),
        ("/t/record", record("read       ", "read       x"), "line 19 of the record is damaged"),
        ("/t/record", record(&source1, "source     -"), "line 9 of the record is damaged"),
        ("/t/record", record(&format!("{source1} "), "source     "), "line 9 of the record is damaged"),
        ("/t/record", record(&format!("{source1} "), "source     \u{20AC}"), "line 9 of the record is damaged"),
    ];
    let programs = programs.into_iter().map(|(rule, why)| (vec![rule], None, why));
    for (rules, file, expected) in programs.chain(files.into_iter().map(|(path, text, why)| (vec![], Some((path, text)), why))) {
        let w = world(&rules);
        w.put("/t/record", RECORD);
        if let Some((path, text)) = file {
            w.put(path, &text);
        }
        let r = plan(&checking(), &w).unwrap();
        assert_eq!(r.stale.join("|"), expected);
        assert!(r.planned == 0 && r.pchs == 0 && w.listed("/shm/hemod-1").is_empty()); // no index, no PCH, no list
        assert!(w.text("/t/headers/K1.h").is_none());
        assert!(r.show(1).starts_with("0 of 7 C++ compiles can use a PCH, because the package's record is stale (1 ms)\n  stale: "));
    }
    let w = world(&[]);
    assert_eq!(plan(&checking(), &w).unwrap().stale, ["the record can't be read"]);
    w.put("/t/record", RECORD);
    w.remove("/i/more.h");
    assert_eq!(plan(&checking(), &w).unwrap().stale, ["/i/more.h is gone"]);
}

#[test]
fn what_is_no_difference() {
    let flags = CC1.replace("\"-source-date-epoch\" \"5\"", "\"-ferror-limit\" \"9\" \"-fmessage-length=80\" \"-fno-color-diagnostics\"");
    let cases = [
        (vec![says("-###", "", &flags)], "/etc/cmake", "another version\n".to_string()), // no compile reads it
        (vec![], "/w/src/alone.cpp", "int other;\n".into()),                              // gets no PCH
        (vec![], "/w/b/x_autogen/ui_x.h", "int made;\n".into()),
        (vec![], "/w/b/not-there.h", "int made;\n".into()),
        (vec![], "/t/record", format!("package    x\nresult     pass\n{RECORD}")),
    ];
    for (rules, path, text) in cases {
        let w = world(&rules);
        w.put("/t/record", RECORD);
        w.put(path, &text);
        let r = plan(&checking(), &w).unwrap();
        assert!(r.stale.is_empty() && r.planned == 6, "{path}: {:?}", r.stale);
    }
}

#[test]
fn a_record_is_not_made_from_an_accident() {
    let twice = "K1\t/w/src/a.cpp\nK1\t/w/src/b.cpp\nK1\t/w/src/c.cpp\nK1\t/w/src/d.cpp\nK1\t/w/src/d.cpp\nK1\t/w/src/f.cpp\nK2\t/w/src/alone.cpp\n";
    let header = "c++-header /t/headers/K1.h";
    let cases = [
        (fails(header, ""), "a PCH couldn't be built: no error message"),
        (fails(header, "fatal error: No space left on device\n"), "a PCH couldn't be built: fatal error: No space left on device"),
        (fails("-O2 -I/w/src -w -c", ""), "a PCH couldn't be tested"),
        (fails("sha256sum", ""), "Clang's own files can't be read"),
        (says("-###", "", "gcc version 16\n"), "can't tell which Clang this is"),
        (fails("--reads", "hemod-key: can't read /w/x\n"), "hemod-key: can't read /w/x"),
        (says("--reads", &format!("{}\n", sum_of('1')), ""), "hemod-key gave another number of answers"),
        (says("--reads", &format!("{}{}\n", reads_text(), sum_of('1')), ""), "hemod-key gave another number of answers"),
        (says("--reads", &reads_text().replace("- /i/more.h", "- /i/gone.h"), ""), "a compile read /i/gone.h, which is gone"),
        (says("--batch", twice, ""), "two compiles of WORK/src/d.cpp with the same flags read other files"),
    ];
    for (rule, why) in cases {
        writes_nothing(&world(&[rule]), why);
    }
    // This one goes wrong every time.
    let w = world(&[fails(header, "/i/q.h:1:1: error: unknown type\n")]);
    assert_eq!(plan(&writing(), &w).unwrap().planned, 0);
    assert!(w.text("/t/record").unwrap().contains("\npch        unused: its PCH couldn't be built\n"));
}

#[test]
fn a_pch_that_is_no_good() {
    // One that can't be tested isn't used, and that isn't a difference.
    let w = world(&[fails("-O2 -I/w/src -w -c", "")]);
    w.put("/t/record", RECORD);
    let r = plan(&checking(), &w).unwrap();
    assert!(r.stale.is_empty() && r.planned == 0 && why(&r).contains("6 its PCH couldn't be tested"));
    assert_eq!(w.listed("/shm/hemod-1"), "");
    // One that adds code to every object. That is recorded, so a later plan doesn't build it.
    let w = world(&[makes("-include-pch", 91, "")]);
    assert_eq!(plan(&writing(), &w).unwrap().planned, 0);
    assert!(w.text("/t/record").unwrap().contains("\npch        unused: its PCH would add something to every object\nargs "));
    let before = w.calls.lock().unwrap().len();
    let r = plan(&checking(), &w).unwrap();
    assert!(r.stale.is_empty() && r.planned == 0 && why(&r).contains("6 its PCH would add something to every object"));
    assert!(!w.calls.lock().unwrap()[before..].iter().any(|c| c.contains("-fno-pch-timestamp")));
}
