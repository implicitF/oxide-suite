//! The record of a package: its groups, and everything their check depended on. If any of
//! that changed, the record is stale, and the package builds without groups.

use crate::build;
use oxide_core::{in_parallel, sha256, split};
use std::collections::BTreeMap;
use std::process::Command;

#[derive(Debug, Default, PartialEq, Clone)]
pub struct Record {
    pub about: Vec<(String, String)>,
    /// Checksum and path of the compiler and its libraries.
    pub programs: Vec<(String, String)>,
    /// Checksum and path of each build.ninja. It has every command, and what goes where.
    pub builds: Vec<(String, String)>,
    /// Different options, and a checksum of what Clang makes of them on this computer.
    pub flags: Vec<(String, Vec<String>)>,
    pub groups: Vec<Group>,
    /// Checksum and path of every file that any group reads.
    pub read: Vec<(String, String)>,
}

#[derive(Debug, Default, PartialEq, Clone)]
pub struct Group {
    pub flags: usize,
    /// A checksum of the names of all files it reads.
    pub list: String,
    /// A checksum of the text that was compiled for the check, so that the same is built.
    pub text: String,
    pub dir: String,
    /// Object and source, in the order in which they are compiled.
    pub members: Vec<(String, String)>,
    /// Which member's object gets the code of all.
    pub lead: usize,
    pub modules: bool,
}

/// The directory that the package is built in, which differs from build to build.
#[derive(Clone)]
pub struct Work {
    given: String,
    real: String,
}

impl Work {
    pub fn new(dir: &str) -> Work {
        let real = std::fs::canonicalize(dir).map_or_else(|_| dir.to_string(), |p| p.to_string_lossy().into_owned());
        Work { given: dir.trim_end_matches('/').into(), real }
    }

    pub fn hide(&self, text: &str) -> String {
        // One can be the start of the other, so the longer one goes first.
        let (a, b) = if self.given.len() > self.real.len() { (&self.given, &self.real) } else { (&self.real, &self.given) };
        text.replace(a.as_str(), "WORK").replace(b.as_str(), "WORK")
    }

    pub fn show(&self, text: &str) -> String {
        text.replace("WORK/", &format!("{}/", self.given))
    }

    pub fn owns(&self, path: &str) -> bool {
        [&self.given, &self.real].iter().any(|d| path.strip_prefix(d.as_str()).is_some_and(|r| r.starts_with('/')))
    }

    /// The checksum of a file. The name of the directory in it is no difference.
    pub fn sum(&self, path: &str) -> Option<String> {
        let data = std::fs::read(path).ok()?;
        if !self.owns(path) {
            return Some(sha256::hex_of(&data));
        }
        Some(match String::from_utf8(data) {
            Ok(text) => sha256::hex_of(self.hide(&text).as_bytes()),
            Err(e) => sha256::hex_of(e.as_bytes()),
        })
    }

    /// The same for build.ninja, in which the wrapper can have any path.
    pub fn build_sum(&self, path: &str) -> Option<String> {
        let text = String::from_utf8(std::fs::read(path).ok()?).ok()?;
        // In the names of files, Ninja needs "$ " for a space.
        let ninja = Work { given: self.given.replace(' ', "$ "), real: self.real.replace(' ', "$ ") };
        let mut text = without_path_names(&ninja.hide(&self.hide(&text)));
        // Portage's directory for temporary files is next to it, and has the Python to use.
        for dir in [&self.given, &self.real] {
            if let Some((next, _)) = dir.rsplit_once('/').filter(|(next, _)| !next.is_empty()) {
                text = text.replace(&format!("{next}/temp/"), "TEMP/");
            }
        }
        let mut out = String::with_capacity(text.len());
        let mut rest = text.as_str();
        while let Some(at) = rest.find("/alloycc++") {
            let from = rest[..at].rfind(|c: char| c.is_whitespace() || c == '=' || c == '"').map_or(0, |p| p + 1);
            out += &rest[..from];
            out += "ALLOYCXX";
            rest = &rest[at + 10..];
        }
        out += rest;
        Some(sha256::hex_of(steps(&out).join("\n").as_bytes()))
    }
}

/// The steps of a build.ninja, sorted. CMake can write them in another order each time, and
/// that doesn't matter. The order of the files in one step does, but not if the step only
/// gives a name to several others.
fn steps(text: &str) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    for line in text.lines().filter(|l| !l.trim().is_empty() && !l.starts_with('#')) {
        match all.last_mut() {
            Some(step) if line.starts_with(' ') => {
                step.push('\n');
                step.push_str(line);
            }
            _ => all.push(line.to_string()),
        }
    }
    for step in all.iter_mut().filter(|s| s.starts_with("build ") && s.contains(": phony ") && !s.contains('$')) {
        let mut words: Vec<&str> = step.split_whitespace().collect();
        words.sort();
        *step = words.join(" ");
    }
    all.sort();
    all
}

/// A checksum of a list of files.
pub fn list_sum(work: &Work, read: &[String]) -> String {
    let mut names: Vec<String> = read.iter().map(|p| work.hide(p)).collect();
    names.sort();
    names.dedup();
    sha256::hex_of(names.join("\n").as_bytes())
}

/// A checksum of the text of a group: which files it has, in which order.
pub fn text_sum(work: &Work, text: &str) -> String {
    sha256::hex_of(work.hide(text).as_bytes())
}

/// One line, from which the words can be told apart again.
fn one_line(words: &[String]) -> String {
    words.iter().map(|w| format!("'{}'", w.replace('\'', "'\\''"))).collect::<Vec<_>>().join(" ")
}

/// What Clang makes of the options: `/etc/clang` adds to them, and -march=native stands for
/// something else on each computer. Also the version and the program.
pub fn expand(real: &str, flags: &[String], work: &Work) -> Result<(String, String, String), String> {
    let out = Command::new(real).args(&flags[1..]).args(["-###", "-c", "-x", "c++", "/dev/null", "-o", "/dev/null"]).env("LC_ALL", "C").output().map_err(|e| format!("can't run {real}: {e}"))?;
    let text = String::from_utf8_lossy(&out.stderr);
    let line = text.lines().find(|l| l.contains(" \"-cc1\" ")).ok_or_else(|| format!("{real} isn't Clang, or doesn't take these options"))?;
    let words = split(line.trim()).ok_or("can't read what Clang prints")?;
    let mut kept = Vec::new();
    let mut rest = words[1..].iter();
    while let Some(w) = rest.next() {
        match w.as_str() {
            "-source-date-epoch" | "-ferror-limit" => drop(rest.next()),
            // It names the current directory, only for debug information.
            _ if w.starts_with("-fmessage-length=") || w.starts_with("-fdebug-compilation-dir=") || w.starts_with("-fcoverage-compilation-dir=") || w.contains("color-diagnostics") => {}
            _ => kept.push(work.hide(w)),
        }
    }
    let version = text.lines().find(|l| l.contains("clang version")).unwrap_or("").trim().to_string();
    Ok((sha256::hex_of(kept.join("\0").as_bytes()), version, words[0].clone()))
}

/// The checksum and path of the compiler and its own libraries.
pub fn programs(program: &str) -> Result<Vec<(String, String)>, String> {
    let ldd = Command::new("ldd").arg(program).env("LC_ALL", "C").output().map_err(|e| format!("can't run ldd: {e}"))?;
    let mut paths = vec![std::fs::canonicalize(program).map_err(|e| format!("{program}: {e}"))?];
    for line in String::from_utf8_lossy(&ldd.stdout).lines() {
        if let Some((name, rest)) = line.split_once(" => ") {
            if name.trim().starts_with("libLLVM") || name.trim().starts_with("libclang") {
                paths.push(std::fs::canonicalize(rest.split(" (").next().unwrap_or(rest)).map_err(|e| format!("{rest}: {e}"))?);
            }
        }
    }
    paths.sort();
    // These are large, and this program is faster than ours if the processor can help.
    let sums = in_parallel(&paths, 8, |p| Command::new("sha256sum").arg("--").arg(p).output());
    paths.iter().zip(sums).map(|(p, s)| {
        let s = s.map_err(|e| format!("can't run sha256sum: {e}"))?;
        let text = String::from_utf8_lossy(&s.stdout).into_owned();
        let sum = text.split(' ').next().filter(|s| s.len() == 64).ok_or_else(|| format!("can't read {}", p.display()))?;
        Ok((sum.to_string(), p.to_string_lossy().into_owned()))
    }).collect()
}

impl Record {
    pub fn render(&self) -> String {
        let mut t = String::from("alloy 3\n");
        self.about.iter().for_each(|(n, v)| t += &format!("about {n} {v}\n"));
        self.programs.iter().for_each(|(s, p)| t += &format!("program {s} {p}\n"));
        self.builds.iter().for_each(|(s, p)| t += &format!("build {s} {p}\n"));
        self.flags.iter().for_each(|(s, f)| t += &format!("flags {s} {}\n", one_line(f)));
        for g in &self.groups {
            t += &format!("group {} {} {} {} {}\n", g.flags, g.list, g.text, if g.modules { "modules" } else { "plain" }, g.dir);
            g.members.iter().enumerate().for_each(|(n, (o, s))| t += &format!("{} {}\n", if n == g.lead { "lead" } else { "member" }, one_line(&[o.clone(), s.clone()])));
        }
        self.read.iter().for_each(|(s, p)| t += &format!("read {s} {p}\n"));
        t += "end\n";
        t
    }

    pub fn parse(text: &str) -> Result<Record, String> {
        let mut r = Record::default();
        let mut lines = text.lines();
        if lines.next() != Some("alloy 3") {
            return Err("it isn't a record of this version of alloy".into());
        }
        let mut complete = false;
        for line in lines {
            let bad = || format!("this line makes no sense: {line}");
            if complete {
                return Err(bad());
            }
            let (kind, rest) = line.split_once(' ').unwrap_or((line, ""));
            let pair = || rest.split_once(' ').map(|(a, b)| (a.to_string(), b.to_string())).ok_or_else(bad);
            match kind {
                "about" => r.about.push(pair()?),
                "program" => r.programs.push(pair()?),
                "build" => r.builds.push(pair()?),
                "flags" => {
                    let (sum, words) = pair()?;
                    r.flags.push((sum, split(&words).filter(|w| !w.is_empty()).ok_or_else(bad)?));
                }
                "group" => {
                    let f: Vec<&str> = rest.splitn(5, ' ').collect();
                    let [flags, list, text, modules, dir] = f[..] else { return Err(bad()) };
                    r.groups.push(Group { flags: flags.parse().map_err(|_| bad())?, list: list.into(), text: text.into(), dir: dir.into(), members: Vec::new(), lead: usize::MAX, modules: modules == "modules" });
                }
                "member" | "lead" => {
                    let words = split(rest).ok_or_else(bad)?;
                    let [out, source] = &words[..] else { return Err(bad()) };
                    let g = r.groups.last_mut().ok_or_else(bad)?;
                    if kind == "lead" && std::mem::replace(&mut g.lead, g.members.len()) != usize::MAX {
                        return Err(bad());
                    }
                    g.members.push((out.clone(), source.clone()));
                }
                "read" => r.read.push(pair()?),
                "end" => complete = true,
                _ => return Err(bad()),
            }
        }
        let known = r.groups.iter().all(|g| g.members.len() > 1 && g.lead < g.members.len() && g.flags < r.flags.len());
        if !complete || !known || r.groups.is_empty() || r.programs.is_empty() || r.builds.is_empty() {
            return Err("it isn't complete".into());
        }
        Ok(r)
    }

    /// What is no longer as it was. Files that the build itself makes later are looked at by
    /// the wrapper, right after the compile that reads them.
    pub fn stale(&self, real: &str, work: &Work, jobs: usize) -> Vec<String> {
        enum Item<'a> {
            Programs,
            Build(&'a (String, String)),
            Flags(&'a (String, Vec<String>)),
            Read(&'a (String, String)),
        }
        let mut items = vec![Item::Programs];
        items.extend(self.flags.iter().map(Item::Flags));
        items.extend(self.builds.iter().map(Item::Build));
        items.extend(self.read.iter().map(Item::Read));
        let look = |i: &Item| match i {
            Item::Programs => {
                let now = expand(real, &self.flags[0].1, work).and_then(|e| programs(&e.2));
                match now {
                    Ok(now) if now == self.programs => None,
                    Ok(_) => Some("the compiler changed".into()),
                    Err(e) => Some(e),
                }
            }
            Item::Build((sum, path)) => (work.build_sum(&work.show(path)).as_ref() != Some(sum)).then(|| format!("{path} changed, so the package was configured in another way")),
            Item::Flags((sum, flags)) => {
                let flags: Vec<String> = flags.iter().map(|f| work.show(f)).collect();
                match expand(real, &flags, work) {
                    Ok(now) if now.0 == *sum => None,
                    Ok(_) => Some("Clang's own settings, or this processor, are different".into()),
                    Err(e) => Some(e),
                }
            }
            Item::Read((sum, path)) => {
                let place = work.show(path);
                match work.sum(&place) {
                    Some(now) if now == *sum => None,
                    None if work.owns(&place) => None, // made during the build
                    None => Some(format!("{path} is gone")),
                    Some(_) => Some(format!("{path} changed")),
                }
            }
        };
        let mut found: Vec<String> = in_parallel(&items, jobs, look).into_iter().flatten().collect();
        found.dedup();
        found
    }
}

/// Some names are made from the whole path of what they are for, so they are different in each
/// directory: CMake's lists of files, `CMakeFiles/d/SHA256.d`, and the steps for translations of
/// KDE's KI18n, `pofiles-MD5` and `tsfiles-MD5`. What they are for is in the same step.
fn without_path_names(text: &str) -> String {
    [("CMakeFiles/d/", 64), ("pofiles-", 32), ("tsfiles-", 32)].iter().fold(text.to_string(), |text, &(place, len)| {
        let mut parts = text.split(place);
        let mut out = parts.next().unwrap_or_default().to_string();
        for part in parts {
            let digits = part.bytes().take_while(u8::is_ascii_hexdigit).count();
            // Exactly a checksum, and not the start of a longer name.
            let named = digits == len && !part[len..].starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_');
            out += place;
            out += if named { "PATH" } else { "" };
            out += if named { &part[len..] } else { part };
        }
        out
    })
}

/// Which file in `DIR/out` tells the wrapper what to do for an object.
pub fn key(dir: &str, out: &str) -> String {
    sha256::hex_of(format!("{}\0{out}", crate::learn::join("/", dir)).as_bytes())[..32].to_string()
}

/// What the wrapper has to know about one group.
#[derive(Debug, PartialEq, Default)]
pub struct Task {
    pub list: String,
    pub text: String,
    pub modules: bool,
    pub members: Vec<(String, String)>,
    /// Files in the build directory, with their checksums.
    pub own: Vec<(String, String)>,
}

impl Task {
    pub fn render(&self) -> String {
        let mut t = format!("{}\n{}\n{}\n", self.list, self.text, self.modules);
        self.members.iter().for_each(|(o, s)| t += &format!("m{o}\t{s}\n"));
        self.own.iter().for_each(|(s, p)| t += &format!("r{s}\t{p}\n"));
        t
    }

    pub fn parse(text: &str) -> Option<Task> {
        let mut lines = text.lines();
        let mut t = Task { list: lines.next()?.into(), text: lines.next()?.into(), modules: lines.next()? == "true", ..Task::default() };
        for line in lines {
            let (a, b) = line.get(1..)?.split_once('\t')?;
            if line.starts_with('m') { &mut t.members } else { &mut t.own }.push((a.into(), b.into()));
        }
        (t.members.len() > 1).then_some(t)
    }
}

/// Writes what the wrapper needs to `to`, and returns how many files are in how many groups.
pub fn prepare(r: &Record, work: &Work, to: &str) -> Result<(usize, usize), String> {
    let at = |path: String| move |e: std::io::Error| format!("{path}: {e}");
    let own: BTreeMap<&str, &str> = r.read.iter().filter(|(_, p)| p.starts_with("WORK/")).map(|(s, p)| (p.as_str(), s.as_str())).collect();
    std::fs::create_dir_all(format!("{to}/out")).map_err(at(to.into()))?;
    std::fs::write(format!("{to}/empty.cpp"), "").map_err(at(to.into()))?;
    std::fs::write(format!("{to}/work"), &work.given).map_err(at(to.into()))?;
    let all: String = own.iter().map(|(p, s)| format!("{s}\t{p}\n")).collect();
    std::fs::write(format!("{to}/own"), all).map_err(at(to.into()))?;
    let mut files = 0;
    for (n, g) in r.groups.iter().enumerate() {
        let dir = work.show(&g.dir);
        let members: Vec<(String, String)> = g.members.iter().map(|(o, s)| (o.clone(), work.show(s))).collect();
        std::fs::write(format!("{to}/{n}.task"), Task { list: g.list.clone(), text: g.text.clone(), modules: g.modules, members: members.clone(), own: Vec::new() }.render()).map_err(at(to.into()))?;
        for (i, (out, _)) in members.iter().enumerate() {
            std::fs::write(format!("{to}/out/{}", key(&dir, out)), format!("{} {n}\n", if i == g.lead { "all" } else { "none" })).map_err(at(to.into()))?;
        }
        files += members.len();
    }
    Ok((files, r.groups.len()))
}

/// Makes the record of what was found.
pub fn make(learned: &crate::learn::Learned, files: &[build::Compile], dirs: &[String], real: &str, work: &Work, jobs: usize) -> Result<Record, String> {
    let mut r = Record::default();
    let mut known: BTreeMap<Vec<String>, usize> = BTreeMap::new();
    let mut read: Vec<String> = Vec::new();
    for g in &learned.groups {
        let first = &files[g.files[0]];
        let mut flags: Vec<String> = first.flags.iter().map(|f| work.hide(f)).collect();
        flags[0] = "clang++".into();
        let n = match known.get(&flags) {
            Some(n) => *n,
            None => {
                let (sum, version, program) = expand(real, &first.flags, work)?;
                if r.programs.is_empty() {
                    r.programs = programs(&program)?;
                    r.about.push(("compiler".into(), version));
                }
                r.flags.push((sum, flags.clone()));
                known.insert(flags, r.flags.len() - 1);
                r.flags.len() - 1
            }
        };
        r.groups.push(Group {
            flags: n,
            list: list_sum(work, &g.read),
            text: text_sum(work, &g.text),
            dir: work.hide(&first.dir),
            members: g.files.iter().map(|i| (files[*i].out.clone(), work.hide(&files[*i].source))).collect(),
            lead: g.files.iter().position(|i| *i == g.lead).ok_or("a group has no leader")?,
            modules: first.modules,
        });
        read.extend(g.read.iter().cloned());
    }
    if r.groups.is_empty() {
        return Err("no files fit together".into());
    }
    read.sort();
    read.dedup();
    for d in dirs {
        // CMake can write it again during the build. What counts is how it was before.
        let (path, first) = (format!("{d}/build.ninja"), format!("{d}/build.ninja.configured"));
        r.builds.push((work.build_sum(&first).or_else(|| work.build_sum(&path)).ok_or_else(|| format!("can't read {path}"))?, work.hide(&path)));
    }
    for (path, sum) in read.iter().zip(in_parallel(&read, jobs, |p| work.sum(p))) {
        r.read.push((sum.ok_or_else(|| format!("can't read {path}"))?, work.hide(path)));
    }
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record() -> Record {
        let s = |t: &str| t.to_string();
        Record {
            about: vec![(s("package"), s("a/b-1"))],
            programs: vec![(s("1"), s("/usr/bin/clang"))],
            builds: vec![(s("2"), s("WORK/b/build.ninja"))],
            flags: vec![(s("3"), vec![s("clang++"), s("-DX=\"a b\""), s("-I/it's")])],
            groups: vec![Group { flags: 0, list: s("4"), text: s("6"), dir: s("WORK/b"), members: vec![(s("a.o"), s("WORK/a b.cpp")), (s("c.o"), s("WORK/c.cpp"))], lead: 1, modules: true }],
            read: vec![(s("5"), s("/usr/include/with space.h"))],
        }
    }

    #[test]
    fn a_record_survives_the_trip() {
        assert_eq!(Record::parse(&record().render()), Ok(record()));
    }

    #[test]
    fn a_damaged_record_is_refused() {
        let text = record().render();
        for end in 0..text.len() - 1 {
            assert!(Record::parse(&text[..end]).is_err(), "cut at {end}");
        }
        assert!(Record::parse(&(text.clone() + "read 1 /x\n")).is_err());
        assert!(Record::parse(&text.replace("alloy 3", "alloy 2")).is_err());
        assert!(Record::parse(&text.replace("group 0", "group 7")).is_err());
        assert!(Record::parse("alloy 3\nprogram 1 /a\nbuild 2 b\nend\n").is_err());
        // Exactly one member leads.
        assert!(Record::parse(&text.replace("lead ", "member ")).is_err());
        assert!(Record::parse(&text.replace("member ", "lead ")).is_err());
    }

    #[test]
    fn a_task_survives_the_trip() {
        let t = Task { list: "x".into(), text: "y".into(), modules: false, members: vec![("a.o".into(), "/a b".into()), ("c.o".into(), "/c".into())], own: vec![("1".into(), "/w/x".into())] };
        assert_eq!(Task::parse(&t.render()), Some(t));
        assert_eq!(Task::parse("x\ny\nfalse\n"), None);
    }

    #[test]
    fn hides_the_directory_and_the_wrapper() {
        let dir = std::env::temp_dir().join(format!("alloy-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let w = Work { given: dir.to_string_lossy().into(), real: dir.to_string_lossy().into() };
        let sum = |text: &str| {
            let p = dir.join("build.ninja");
            std::fs::write(&p, text).unwrap();
            w.build_sum(p.to_str().unwrap()).unwrap()
        };
        let a = sum(&format!("command = /usr/local/bin/alloycc++ -c {}/a.cpp\n", w.given));
        assert_eq!(a, sum("command = /home/x/alloycc++ -c WORK/a.cpp\n"));
        assert_ne!(a, sum("command = /home/x/alloycc++ -c WORK/b.cpp\n"));
        // CMake's names for lists of files come from the path.
        let auto = |name: String, more: &str| sum(&format!("build x: CC\n  depfile = CMakeFiles/d/{name}.d{more}\n"));
        assert_eq!(auto("0a".repeat(32), ""), auto("f1".repeat(32), ""));
        assert_ne!(auto("0a".repeat(32), ""), auto("0a".repeat(32), "x"));
        assert_ne!(auto("0a".repeat(31), ""), auto("f1".repeat(31), ""));
        assert_ne!(auto("0é".repeat(32), ""), auto("1é".repeat(32), ""));
        // KDE's steps for translations are named after the path too, but only those.
        let (one, two) = ("0123456789abcdef".repeat(2), "fedcba9876543210".repeat(2));
        for name in ["pofiles-", "CMakeFiles/tsfiles-"] {
            assert_eq!(sum(&format!("build {name}{one}: phony x\n")), sum(&format!("build {name}{two}: phony x\n")));
            assert_ne!(sum(&format!("build {name}{one}: phony x\n")), sum(&format!("build {name}{two}: phony y\n")));
            assert_ne!(sum(&format!("build {name}{one}0: phony x\n")), sum(&format!("build {name}{two}0: phony x\n")));
        }
        assert_ne!(sum(&format!("build other-{one}: phony x\n")), sum(&format!("build other-{two}: phony x\n")));
        // Portage's own Python is in a directory next to it.
        let temp = std::env::temp_dir().to_string_lossy().into_owned();
        assert_eq!(sum(&format!("c = {temp}/temp/python3.14/bin/python3 x\n")), sum("c = TEMP/python3.14/bin/python3 x\n"));
        assert_ne!(sum(&format!("c = {temp}/temp/python3.14/bin/python3 x\n")), sum(&format!("c = {temp}/temp/python3.13/bin/python3 x\n")));
        // Only the order of the steps may change, and that of names for others.
        let b = sum("build a: LINK x.o y.o\n  F = 1\n\nbuild b: CC b.c\n  F = 2\nbuild all: phony a b\n");
        assert_eq!(b, sum("build all: phony b a\nbuild b: CC b.c\n  F = 2\n# x\nbuild a: LINK x.o y.o\n  F = 1\n"));
        assert_ne!(b, sum("build a: LINK y.o x.o\n  F = 1\n\nbuild b: CC b.c\n  F = 2\nbuild all: phony a b\n"));
        assert_ne!(b, sum("build a: LINK x.o y.o\n  F = 2\n\nbuild b: CC b.c\n  F = 1\nbuild all: phony a b\n"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
