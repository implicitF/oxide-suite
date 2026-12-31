//! What a package was compared with, and what is different now. The format is described in
//! docs/PLAN.md.

use super::graph::split;
use super::system::{in_parallel, System};
use super::{from_dir, normalize, text_of};
use crate::reads;
use std::collections::{BTreeSet, HashMap, HashSet};

/// The lock in a package's record: everything the comparison of that package holds for.
/// Paths in the work directory start with `WORK`, because a package is compared in another
/// directory than it is installed from.
#[derive(Default)]
pub struct Lock {
    /// The first line of `clang++ --version`.
    pub compiler: String,
    /// `SUM PATH` of Clang and its libraries. A new revision of the package has the same version.
    pub programs: Vec<String>,
    pub pchs: Vec<Pch>,
    /// `SUM PATH` of everything else that the compiles with a PCH read, and that is there
    /// before the build.
    pub read: Vec<String>,
    /// The same for what the build makes. The planner can't check these. hemocc++ does,
    /// with the checksums in `Pch::reads`. The list is for the hook, to say what changed.
    pub made: Vec<String>,
}

#[derive(Clone, Default)]
pub struct Pch {
    /// Why this PCH isn't used after all, or empty.
    pub unused: String,
    /// Clang's own arguments, with those from its configuration files.
    pub args: String,
    /// The headers it is made of, in order.
    pub headers: Vec<String>,
    pub sources: Vec<String>,
    /// For each source, the checksum of all that its compile read, from `hemod-key
    /// --reads`. Empty if this PCH isn't used.
    pub reads: Vec<String>,
    /// `SUM PATH` of every file in it.
    pub files: Vec<String>,
}

/// Records in another format are never accepted. Also raise this if a PCH is made or used
/// in another way, because what was compared doesn't hold for that.
const FORMAT: &str = "2";
const SUM: usize = 64;

/// The path in `SUM PATH`.
pub fn path_of(line: &str) -> &str {
    line.get(SUM + 1..).unwrap_or("")
}

fn has_sum(line: &str) -> bool {
    line.len() > SUM + 1 && line.as_bytes()[SUM] == b' '
}

/// The work directory, as given and with links resolved.
pub struct Work {
    pub given: String,
    pub real: String,
}

impl Work {
    /// `text` with every form of the work directory replaced.
    pub fn hide(&self, text: &str) -> String {
        // One can be the end of the other, so the longer one goes first.
        let (a, b) = if self.given.len() > self.real.len() { (&self.given, &self.real) } else { (&self.real, &self.given) };
        text.replace(a, "WORK").replace(b, "WORK")
    }

    /// Where a path from a record is now.
    pub fn show(&self, path: &str) -> String {
        path.strip_prefix("WORK/").map_or_else(|| path.to_string(), |rest| format!("{}/{rest}", self.given))
    }

    /// `SUM PATH` for a file, or `None` if it can't be read. Files that `configure` wrote
    /// may contain the work directory, which isn't a difference.
    pub fn sum(&self, sys: &dyn System, path: &str) -> Option<String> {
        if path.contains('\n') {
            return None;
        }
        let data = sys.read(path).ok()?;
        let work = reads::Work { given: self.given.as_bytes(), real: self.real.as_bytes() };
        Some(match work.inside(path.as_bytes()) {
            Some(_) => format!("{} {}", work.sum(&data), self.hide(path)),
            None => format!("{} {path}", crate::sha256::hex_of(&data)),
        })
    }

    /// The arguments of Clang's own `-cc1` command, from the output of `-###`. This is the
    /// only place that shows what `/etc/clang` adds and what `-march=native` means. Left
    /// out is what differs in every build and doesn't change the result: names of the
    /// source and the object, colours, and the date for `__DATE__`, which no compile with a
    /// PCH uses.
    pub fn args_of(&self, output: &str) -> Option<Vec<String>> {
        let words = split(cc1_line(output)?.trim())?;
        let mut kept = Vec::new();
        let mut rest = words.get(1..words.len().max(2) - 1)?.iter(); // the last one is the source
        while let Some(w) = rest.next() {
            match w.as_str() {
                "-o" | "-main-file-name" | "-source-date-epoch" | "-ferror-limit" => drop(rest.next()),
                "-fcolor-diagnostics" | "-fno-color-diagnostics" => {}
                _ if w.starts_with("-fmessage-length=") => {}
                _ => kept.push(self.hide(w)),
            }
        }
        Some(kept)
    }
}

/// `SUM PATH` for each file, from the output of `sha256sum`.
pub fn sums_of(output: &str) -> Vec<String> {
    output.lines().filter(|l| l.len() > SUM + 2).map(|l| l.replace("  ", " ")).collect()
}

/// One line, from which the words can be told apart again.
pub fn one_line(words: &[String]) -> String {
    let safe: Vec<String> = words.iter().map(|w| w.replace('\\', "\\\\").replace('\n', "\\n").replace(' ', "\\ ")).collect();
    safe.join(" ")
}

fn cc1_line(output: &str) -> Option<&str> {
    output.lines().find(|l| l.contains(" \"-cc1\" "))
}

/// Clang's version and its program, from the output of `-###`.
pub fn compiler_of(output: &str) -> Option<(String, String)> {
    let program = split(cc1_line(output)?.trim())?.into_iter().next()?;
    let version = output.lines().find(|l| l.contains("clang version "))?;
    Some((version.trim().to_string(), program))
}

/// Clang's own libraries, from the output of `ldd`. The program itself is tiny.
pub fn libraries(ldd: &str) -> Vec<String> {
    let path = |line: &str| {
        let (name, rest) = line.split_once(" => /")?;
        let ours = name.trim().starts_with("libclang") || name.trim().starts_with("libLLVM");
        ours.then(|| normalize(&format!("/{}", rest.rfind(" (").map_or(rest, |end| &rest[..end]))))
    };
    let mut found: Vec<String> = ldd.lines().filter_map(path).collect();
    found.sort();
    found
}

/// The files in a dependency list that Clang wrote for make, as in `x.pch: a b\ c`.
pub fn dependencies(list: &[u8], dir: &str) -> Vec<String> {
    let files = reads::words(list).unwrap_or_default();
    // A name that isn't text becomes one that doesn't exist, so it can't be missed.
    files.iter().map(|f| from_dir(dir, &text_of(f))).collect::<BTreeSet<_>>().into_iter().collect()
}

/// What the compile of each object read, from `ninja -t deps` of a finished build, by
/// directory and object. A line `build-dir DIR` comes before the output for each directory.
/// Going by the sources wouldn't do: CMake's own steps read them too, and two targets can
/// compile the same one with other headers.
pub fn files_read(deps: &str) -> HashMap<(String, String), Vec<String>> {
    let mut found: HashMap<_, Vec<String>> = HashMap::new();
    let mut dir = "/";
    let mut of = None;
    for line in deps.lines() {
        if let Some(file) = line.strip_prefix("    ") {
            if let Some(of) = &of {
                found.entry((dir.to_string(), String::clone(of))).or_default().push(from_dir(dir, file));
            }
        } else if let Some(d) = line.strip_prefix("build-dir ") {
            dir = d;
            of = None;
        } else {
            // Not an entry that Ninja calls stale: the object is newer than the list.
            of = line.split_once(": #deps ").filter(|_| line.ends_with("(VALID)")).map(|(object, _)| object.to_string());
        }
    }
    found
}

fn entry(name: &str, value: &str) -> String {
    format!("{name:<11}{value}\n")
}

impl Lock {
    pub fn render(&self) -> String {
        let all = |name, list: &[String]| list.iter().map(|x| entry(name, x)).collect::<String>();
        let mut blocks: Vec<String> = self.pchs.iter().map(|p| {
            let what = if p.unused.is_empty() {
                format!("{} sources, {} headers, {} files", p.sources.len(), p.headers.len(), p.files.len())
            } else {
                format!("unused: {}", p.unused)
            };
            let reads = p.reads.iter().map(String::as_str).chain(std::iter::repeat("-"));
            let sources: String = p.sources.iter().zip(reads).map(|(s, r)| entry("source", &format!("{r} {s}"))).collect();
            entry("pch", &what) + &entry("args", &p.args) + &all("header", &p.headers) + &sources + &all("file", &p.files)
        }).collect();
        blocks.sort();
        let s = entry("compiler", &self.compiler) + &all("program", &self.programs) + &blocks.concat() + &all("read", &self.read) + &all("made", &self.made);
        entry("lock", FORMAT) + &s + &entry("end", &s.lines().count().to_string())
    }

    /// Reads the lock from a record. What comes before it is for people.
    pub fn parse(text: &str) -> Result<Lock, String> {
        let mut lines = text.lines().enumerate().skip_while(|(_, l)| !l.starts_with("lock "));
        let (from, first) = lines.next().ok_or("the record has no lock")?;
        if entry("lock", FORMAT).trim_end() != first {
            return Err("the record was made by another version of hemod".into());
        }
        let mut l = Lock::default();
        while let Some((i, line)) = lines.next() {
            let damaged = || format!("line {} of the record is damaged", i + 1);
            let (name, value) = line.split_at_checked(11).filter(|(n, v)| n.ends_with(' ') && !v.is_empty()).ok_or_else(damaged)?;
            let own = value.to_string();
            let ok = match (name.trim(), l.pchs.last_mut()) {
                ("end", _) if value == (i - from - 1).to_string() && lines.next().is_none() => return Ok(l),
                ("end", _) => return Err("the record isn't complete".into()),
                ("compiler", _) => {
                    l.compiler = own;
                    true
                }
                (list @ ("program" | "read" | "made"), _) => {
                    match list {
                        "program" => &mut l.programs,
                        "read" => &mut l.read,
                        _ => &mut l.made,
                    }
                    .push(own);
                    has_sum(value)
                }
                ("pch", _) => {
                    l.pchs.push(Pch { unused: value.strip_prefix("unused: ").unwrap_or("").into(), ..Pch::default() });
                    true
                }
                ("args", Some(p)) => {
                    p.args = own;
                    true
                }
                ("header", Some(p)) => {
                    p.headers.push(own);
                    true
                }
                ("source", Some(p)) => match value.strip_prefix("- ") {
                    Some(source) => {
                        p.sources.push(source.into());
                        !p.unused.is_empty() // no compile uses this PCH
                    }
                    None => {
                        p.sources.push(path_of(value).into());
                        p.reads.push(value.get(..SUM).unwrap_or("").into());
                        has_sum(value) && p.unused.is_empty()
                    }
                },
                ("file", Some(p)) => {
                    p.files.push(own);
                    has_sum(value)
                }
                _ => false,
            };
            if !ok {
                return Err(damaged());
            }
        }
        Err("the record isn't complete".into())
    }

    /// Finds each planned PCH in the record. `limited` is how many the limit for memory or
    /// jobs left out of the plan. Only those may be missing.
    pub fn match_plan(&self, planned: &[Pch], limited: usize) -> Match {
        let mut m = Match { of: vec![usize::MAX; planned.len()], reasons: Vec::new() };
        let mut taken = vec![false; self.pchs.len()];
        for (new, of) in planned.iter().zip(&mut m.of) {
            if let Some(k) = (0..taken.len()).find(|k| !taken[*k] && self.pchs[*k].changes(new).is_empty()) {
                taken[k] = true;
                *of = k;
            }
        }
        for (new, _) in planned.iter().zip(&m.of).filter(|(_, of)| **of == usize::MAX) {
            // Compare it with the one that has the least differences, if it has any in common.
            let free = (0..taken.len()).filter(|k| !taken[*k]).map(|k| (k, self.pchs[k].changes(new)));
            match free.min_by_key(|(_, changes)| changes.len()).filter(|(_, changes)| changes.len() < 3) {
                Some((k, changes)) => {
                    taken[k] = true;
                    m.reasons.extend(changes);
                }
                None => m.reasons.push(format!("a PCH that the record doesn't have, for {}", few(&new.sources))),
            }
        }
        let missing: Vec<&Pch> = self.pchs.iter().zip(&taken).filter(|(_, taken)| !**taken).map(|(p, _)| p).collect();
        if missing.len() > limited {
            m.reasons.extend(missing.iter().map(|p| format!("no PCH any more for {}", few(&p.sources))));
        }
        m
    }

    /// Which of the recorded files are different now.
    pub fn changed_files(&self, sys: &dyn System, w: &Work, jobs: usize) -> Vec<String> {
        let mut seen = HashSet::new();
        let all: Vec<&String> = self.pchs.iter().flat_map(|p| &p.files).chain(&self.read).filter(|f| seen.insert(*f)).collect();
        let check = |f: &&String| match w.sum(sys, &w.show(path_of(f))) {
            Some(now) if now == **f => None,
            Some(_) => Some(format!("{} changed", path_of(f))),
            None => Some(format!("{} is gone", path_of(f))),
        };
        in_parallel(&all, jobs, check).into_iter().flatten().collect()
    }

    /// Is Clang the same program, down to the byte?
    pub fn changed_programs(&self, programs: &[String]) -> Vec<String> {
        if programs == self.programs {
            return Vec::new();
        }
        if programs.is_empty() {
            return vec!["Clang's own files can't be read".into()];
        }
        let new: Vec<String> = programs.iter().filter(|p| !self.programs.contains(p)).map(|p| path_of(p).into()).collect();
        vec![format!("another build of Clang with the same version ({})", few(&new))]
    }
}

/// What is new and what is gone, in a few words, or nothing if it is the same.
fn changes<S: AsRef<str> + Eq + std::hash::Hash>(what: &str, old: &[S], new: &[S]) -> Option<String> {
    if old == new {
        return None;
    }
    let not_in = |list: &[S], other: &[S]| {
        let other: HashSet<&S> = other.iter().collect();
        list.iter().filter(|x| !other.contains(x)).map(|x| x.as_ref().to_string()).collect::<Vec<_>>()
    };
    let (more, less) = (not_in(new, old), not_in(old, new));
    let mut parts = Vec::new();
    if !more.is_empty() {
        parts.push(format!("new: {}", few(&more)));
    }
    if !less.is_empty() {
        parts.push(format!("gone: {}", few(&less)));
    }
    if parts.is_empty() {
        parts.push("in another order".into());
    }
    Some(format!("other {what} ({})", parts.join("; ")))
}

fn few(list: &[String]) -> String {
    let mut some = list[..list.len().min(3)].to_vec();
    if list.len() > 3 {
        some.push(format!("and {} more", list.len() - 3));
    }
    some.join(", ")
}

pub struct Match {
    /// For each PCH of the plan, the one in the record.
    pub of: Vec<usize>,
    /// What is different.
    pub reasons: Vec<String>,
}

impl Pch {
    fn changes(&self, new: &Pch) -> Vec<String> {
        let words = |args: &str| args.split(' ').map(String::from).collect::<Vec<_>>();
        let args = if self.args == new.args { None } else { changes("flags", &words(&self.args), &words(&new.args)) };
        let rest = [changes("headers in a PCH", &self.headers, &new.headers), changes("sources that use a PCH", &self.sources, &new.sources)];
        args.into_iter().chain(rest.into_iter().flatten()).collect()
    }

    /// The checksum of what the compile of each source read when it was compared.
    pub fn reads_by_source(&self) -> HashMap<&str, &str> {
        self.sources.iter().map(String::as_str).zip(self.reads.iter().map(String::as_str)).rev().collect()
    }

    /// What is different about the files in a PCH, now that Clang has read them.
    pub fn changed_files(&self, now: &[String]) -> Vec<String> {
        let paths = |list: &[String]| list.iter().map(|f| path_of(f).to_string()).collect::<HashSet<_>>();
        let (was, is, known) = (paths(&self.files), paths(now), self.files.iter().collect::<HashSet<_>>());
        let new = now.iter().filter(|f| !known.contains(f)).map(|f| match path_of(f) {
            path if was.contains(path) => format!("{path} changed"),
            path => format!("{path} is new in a PCH"),
        });
        let gone = self.files.iter().map(|f| path_of(f)).filter(|path| !is.contains(*path)).map(|path| format!("{path} is no longer in a PCH"));
        new.chain(gone).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::super::plan_tests::world;
    use super::*;

    fn list(all: &[&str]) -> Vec<String> {
        all.iter().map(|x| x.to_string()).collect()
    }

    fn pch(args: &str, headers: &[&str], sources: &[&str]) -> Pch {
        Pch { args: args.into(), headers: list(headers), sources: list(sources), ..Pch::default() }
    }

    fn work(given: &str, real: &str) -> Work {
        Work { given: given.into(), real: real.into() }
    }

    #[test]
    fn paths_of_the_work_directory() {
        let w = work("/v/work", "/real/v/work");
        assert_eq!([w.hide("-I/v/work/src"), w.hide("-DX=\"/real/v/work/src\""), w.hide("/v/other")], ["-IWORK/src", "-DX=\"WORK/src\"", "/v/other"]);
        assert_eq!([w.show("WORK/a b.h"), w.show("/usr/WORK/x.h"), w.show("WORKER")], ["/v/work/a b.h", "/usr/WORK/x.h", "WORKER"]);
        let s = world(&[]);
        s.put("/v/work/a.h", "\"/v/work/x\" \"/real/v/work/y\"\n");
        s.put("/other/work/a.h", "\"/other/work/x\" \"/other/work/y\"\n");
        s.put("/usr/a.h", "\"/v/work/x\"\n");
        s.put("/usr/b.h", "\"WORK/x\"\n");
        s.put("/v/work/b.h", "\"WORK/x\" \"WORK/y\"\n");
        let sum = |path: &str| w.sum(&s, path).unwrap()[..SUM].to_string();
        assert_eq!(w.sum(&s, "/v/work/a.h"), work("/other/work", "/other/work").sum(&s, "/other/work/a.h")); // configured in two places
        assert_ne!(sum("/v/work/a.h"), sum("/v/work/b.h")); // the word itself isn't the directory
        assert_ne!(sum("/usr/a.h"), sum("/usr/b.h")); // only the package's own files
        assert!(w.sum(&s, "/usr/none.h").is_none());
    }

    #[test]
    fn clangs_own_arguments() {
        let w = work("/w", "/w");
        let out = "clang version 1\n \"/c\" \"-cc1\" \"-main-file-name\" \"K.h\" \"-D\" \"A=\\\"b c\\\"\" \"-fcolor-diagnostics\" \"-ferror-limit\" \"19\" \"-I\" \"/w/i\" \"-fmessage-length=80\" \"-o\" \"K.pch\" \"-x\" \"c++-header\" \"/t/K.h\"\n";
        assert_eq!(one_line(&w.args_of(out).unwrap()), "-cc1 -D A=\"b\\ c\" -I WORK/i -x c++-header");
        assert_eq!(w.args_of("clang version 1\nclang++: error: no\n"), None);
        assert_eq!(one_line(&list(&["a b", "a\\", "b\nc"])), "a\\ b a\\\\ b\\nc");
        assert_eq!(compiler_of(out), Some(("clang version 1".into(), "/c".into())));
        assert_eq!(compiler_of("gcc\n"), None);
        let ldd = "\tlibLLVM.so.23 => /l/../l/libLLVM.so.23 (0x1)\n\tlibz.so => /l/libz.so (0x2)\n\tlibclang-cpp.so => not found\n";
        assert_eq!(libraries(ldd), ["/l/libLLVM.so.23"]);
        assert_eq!(sums_of(&format!("{}  /a b\n\nx\n", "1".repeat(64))), [format!("{} /a b", "1".repeat(64))]);
    }

    #[test]
    fn lists_of_files() {
        assert_eq!(dependencies(b"/x/a.pch: b.h /i/c\\ d.h \\\n  ../e\\#.h $$$$f.h b.h\n", "/w/b"), ["/i/c d.h", "/w/b/$$f.h", "/w/b/b.h", "/w/e#.h"]);
        assert_eq!(dependencies(b"", "/"), [""; 0]);
        let ok = ", deps mtime 5 (VALID)\n";
        let text = format!("build-dir /w/x\nx_autogen/deps: #deps 2{ok}    ../a.cpp\n    /bin/cmake\n\na.o: #deps 2{ok}    ../a.cpp\n    /i/1.h\n\nz.o: #deps 2{ok}    ../a.cpp\n    /i/2.h\n\nother/a.o: #deps 2{ok}    ../a.cpp\n    /i/4.h\nold.o: #deps 1, deps mtime 5 (STALE)\n    ../old.cpp\nbuild-dir /w/y\na.o: #deps 2{ok}    ../a.cpp\n    /i/3.h");
        let found = files_read(&text);
        let of = |dir: &str, object: &str| found.get(&(dir.to_string(), object.to_string())).map(|f| f.join(" "));
        // Two objects of one source, and one of the same name in another directory.
        assert_eq!([of("/w/x", "a.o").unwrap(), of("/w/x", "other/a.o").unwrap()], ["/w/a.cpp /i/1.h", "/w/a.cpp /i/4.h"]);
        assert_eq!(of("/w/y", "a.o").unwrap(), "/w/a.cpp /i/3.h"); // the last entry has no empty line after it
        assert!(of("/w/x", "old.o").is_none() && of("/w/y", "none.o").is_none());
    }

    #[test]
    fn a_record_comes_back_as_it_was() {
        let sum = "0123456789abcdef".repeat(4);
        let mut a = pch("-cc1 -O2", &["x", "y"], &["WORK/a.cpp"]);
        a.files = vec![format!("{sum} /usr/a b.h")];
        a.reads = vec![sum.clone()];
        let mut b = pch("-cc1 -O2 -m32", &["x"], &["WORK/b.cpp"]);
        b.unused = "no good".into();
        b.sources.push(format!("WORK/{} b.cpp", &sum[..58])); // looks like a checksum and a path
        let lock = |pchs| Lock { compiler: "c".into(), programs: vec![format!("{sum} /c")], pchs, read: vec![format!("{sum} WORK/z.h")], made: vec![format!("{sum} WORK/b/ui_z.h")] };
        let text = lock(vec![a.clone(), b.clone()]).render();
        assert_eq!(text, lock(vec![b, a.clone()]).render()); // the order of the PCHs doesn't matter
        assert_eq!(Lock::parse(&format!("package x\n{text}")).unwrap().render(), text);
        assert_eq!(a.reads_by_source().get("WORK/a.cpp"), Some(&sum.as_str()));
        assert!((1..text.len() - 1).all(|n| Lock::parse(&text[..n]).is_err())); // cut off anywhere
    }

    #[test]
    fn finding_the_pchs_of_a_plan_in_the_record() {
        let (a, b, c) = (pch("-O2", &["x"], &["a.cpp"]), pch("-O2 -m32", &["x"], &["a.cpp"]), pch("-O2 -fPIC", &["x", "y"], &["c.cpp"]));
        let l = Lock { pchs: vec![a.clone(), b.clone(), c.clone()], ..Lock::default() };
        let m = |planned: &[&Pch], limited| l.match_plan(&planned.iter().map(|p| (*p).clone()).collect::<Vec<_>>(), limited);
        let all = m(&[&c, &a, &b], 0);
        assert!(all.of == [2, 0, 1] && all.reasons.is_empty());
        // With little memory or few jobs, the plan has fewer of them.
        assert_eq!(m(&[&b], 2).reasons, [""; 0]);
        assert_eq!(m(&[&b], 1).reasons, ["no PCH any more for a.cpp", "no PCH any more for c.cpp"]);
        assert_eq!(m(&[], 0).reasons.len(), 3);
        // One too many, also if the record has the same one once.
        assert_eq!(m(&[&a, &b, &c, &a], 0).reasons, ["a PCH that the record doesn't have, for a.cpp"]);
        // The reason comes from the most similar one.
        assert_eq!(m(&[&a, &b, &pch("-O2 -fPIC", &["y", "x"], &["c.cpp"])], 0).reasons, ["other headers in a PCH (in another order)"]);
        assert_eq!(m(&[&a, &b, &pch("-O3 -fPIC", &["x", "y"], &["c.cpp", "d.cpp"])], 0).reasons, ["other flags (new: -O3; gone: -O2)", "other sources that use a PCH (new: d.cpp)"]);
    }
}
