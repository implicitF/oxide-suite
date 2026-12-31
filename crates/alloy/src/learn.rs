//! Finds groups of files that can be compiled as one, by trying.
//!
//! Every file is first compiled alone, as far as the code before optimization. Then groups
//! are. A group is only taken if it compiles, and if its code is the same as that of its
//! files. If not, the files that are to blame are taken out and get other neighbours.

use crate::build::{Compile, Uses};
use crate::ir::{self, Meaning};
use oxide_core::{in_parallel, words};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::process::{Command, Stdio};

pub struct Settings {
    /// The most files in a group.
    pub most: usize,
    pub jobs: usize,
    /// How long one group may take, compared with the whole build at full speed.
    pub share: f64,
}

pub struct Group {
    /// In the order in which they are compiled. The first one's object gets the code of all.
    pub files: Vec<usize>,
    pub text: String,
    /// What the compile of the group read.
    pub read: Vec<String>,
}

pub struct Learned {
    pub groups: Vec<Group>,
    pub tried: usize,
    pub notes: BTreeMap<&'static str, usize>,
    pub definitions: usize,
}

struct Compiled {
    meaning: Meaning,
    read: Vec<String>,
}

/// Which members a failed compile blames: those whose lines, or whose headers, have errors.
fn blamed(errors: &str, sources: &[&str]) -> Vec<usize> {
    let member = |line: &str| sources.iter().position(|s| line.strip_prefix(s).is_some_and(|r| r.starts_with(':')));
    let (mut found, mut within) = (HashSet::new(), None);
    for line in errors.lines() {
        if let Some(from) = line.strip_prefix("In file included from ").or_else(|| line.strip_prefix("                 from ")) {
            within = member(from).or(within);
        } else if line.contains(": error: ") || line.contains(": fatal error: ") {
            found.extend(member(line).or(within));
            within = None;
        } else if line.contains(": warning: ") || line.contains(": note: ") {
            within = None;
        }
    }
    let mut found: Vec<usize> = found.into_iter().collect();
    found.sort();
    found
}

/// The text of a group. Macros that a file defines for itself must not reach the next one.
pub fn text(sources: &[(&str, &str)]) -> String {
    let mut out = String::new();
    for (path, contents) in sources {
        out += &format!("#include \"{path}\"\n");
        let mut names: Vec<&str> = contents.lines().filter_map(|l| l.trim_start().strip_prefix('#')?.trim_start().strip_prefix("define")?.trim_start().split(|c: char| !c.is_alphanumeric() && c != '_').next()).filter(|n| !n.is_empty()).collect();
        names.sort();
        names.dedup();
        names.iter().for_each(|n| out += &format!("#undef {n}\n"));
    }
    out
}

/// The library that keeps Clang's output independent of the order of functions.
fn steady() -> Result<String, String> {
    let own = std::env::current_exe().map_err(|e| e.to_string())?;
    let path = own.with_file_name("liballoy_steady.so");
    path.exists().then(|| path.to_string_lossy().into_owned()).ok_or_else(|| format!("{} isn't there", path.display()))
}

/// Without the library, Clang notes that this function can't throw.
fn check_steady(compiler: &str, tmp: &str) -> Result<(), String> {
    let source = format!("{tmp}/check.cpp");
    std::fs::write(&source, "int f() { return 1; }\n").map_err(|e| format!("{source}: {e}"))?;
    let run = |with: &str| -> Result<bool, String> {
        let out = Command::new(compiler).args(["-S", "-emit-llvm", "-Xclang", "-disable-llvm-passes", "-O2", "-o", "-", &source]).env("LD_PRELOAD", with).output().map_err(|e| format!("can't run {compiler}: {e}"))?;
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        if text.contains("define ") { Ok(text.contains("nounwind")) } else { Err(format!("{compiler} doesn't work: {}", String::from_utf8_lossy(&out.stderr))) }
    };
    match (run("")?, run(&steady()?)?) {
        (true, false) => Ok(()),
        _ => Err(format!("alloy can't compare what this {compiler} writes: its output would depend on the order of functions")),
    }
}

/// Compiles one text as far as the code before optimization.
fn compile(dir: &str, flags: &[String], source: &str, tag: &str) -> Result<Compiled, String> {
    let deps = format!("{tag}.d");
    let run = Command::new(&flags[0])
        .args(&flags[1..])
        .args(["-fno-color-diagnostics", "-fno-caret-diagnostics", "-ferror-limit=200", "-S", "-emit-llvm", "-Xclang", "-disable-llvm-passes", "-MD", "-MT", "x", "-MF", &deps, "-o", "-", source])
        .current_dir(dir)
        .env("CCACHE_DISABLE", "1")
        .env("LC_ALL", "C")
        .env("LD_PRELOAD", steady()?)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("can't run {}: {e}", flags[0]))?;
    let list = std::fs::read(&deps).unwrap_or_default();
    let _ = std::fs::remove_file(&deps);
    if !run.status.success() {
        return Err(String::from_utf8_lossy(&run.stderr).into_owned());
    }
    let mut read: Vec<String> = words(&list).unwrap_or_default().into_iter().map(|w| join(dir, &String::from_utf8_lossy(&w))).collect();
    read.sort();
    read.dedup();
    Ok(Compiled { meaning: ir::read(&run.stdout), read })
}

/// A path without `.` and `..`, from a directory.
pub fn join(dir: &str, path: &str) -> String {
    let full = if path.starts_with('/') { path.to_string() } else { format!("{dir}/{path}") };
    let mut parts: Vec<&str> = Vec::new();
    for p in full.split('/') {
        match p {
            "" | "." => {}
            ".." => drop(parts.pop()),
            _ => parts.push(p),
        }
    }
    format!("/{}", parts.join("/"))
}

pub fn learn(files: &[Compile], uses: &[Uses], dir_of: &[usize], took: &[f64], tmp: &str, s: &Settings, say: &dyn Fn(String)) -> Result<Learned, String> {
    let mut notes: BTreeMap<&'static str, usize> = BTreeMap::new();
    // Files belong together if they have the same flags and go into the same things.
    let mut kinds: BTreeMap<(usize, bool, &[String], Vec<usize>), Vec<usize>> = BTreeMap::new();
    let mut seen = HashSet::new();
    let place = |i: usize| uses[dir_of[i]].of.get(&files[i].out);
    for (i, f) in files.iter().enumerate() {
        match place(i) {
            Some(u) if !u.is_empty() && seen.insert((dir_of[i], &f.out)) => kinds.entry((dir_of[i], f.modules, &f.flags, u.iter().map(|x| x.0).collect())).or_default().push(i),
            _ => *notes.entry("not linked into anything").or_default() += 1,
        }
    }
    let mut kinds: Vec<Vec<usize>> = kinds.into_values().collect();
    *notes.entry("no other file with the same flags in the same library").or_default() += kinds.iter().filter(|k| k.len() == 1).count();
    kinds.retain(|k| k.len() > 1);
    for k in &mut kinds {
        k.sort_by_key(|i| place(*i).unwrap()[0].1);
    }
    let wanted: Vec<usize> = kinds.iter().flatten().copied().collect();
    for compiler in wanted.iter().map(|i| &files[*i].flags[0]).collect::<HashSet<_>>() {
        check_steady(compiler, tmp)?;
    }
    say(format!("{} of {} compiles could be in a group; compiling each alone", wanted.len(), files.len()));
    // The longest first, so that none is left for the end.
    let mut wanted = wanted;
    wanted.sort_by(|a, b| took[*b].total_cmp(&took[*a]));
    let alone = in_parallel(&wanted, s.jobs, |i| (*i, compile(&files[*i].dir, &files[*i].flags, &files[*i].source, &format!("{tmp}/s{i}"))));
    let mut meaning: HashMap<usize, Meaning> = HashMap::new();
    for (i, r) in alone {
        match r {
            Ok(c) => drop(meaning.insert(i, c.meaning)),
            Err(_) => *notes.entry("doesn't compile again alone").or_default() += 1,
        }
    }
    let sources: HashMap<usize, String> = meaning.keys().map(|i| (*i, String::from_utf8_lossy(&std::fs::read(&files[*i].source).unwrap_or_default()).into_owned())).collect();

    // A group that takes too long would leave the other processors idle at the end.
    let total: f64 = took.iter().sum();
    let longest = took.iter().copied().fold(0.0, f64::max);
    let limit = (total * s.share).max(longest);
    // What a file adds to a group: its own time without that of the headers, about.
    let base = |k: &[usize]| k.iter().map(|i| took[*i]).fold(f64::MAX, f64::min) * 0.8;
    let fits = |group: &[usize], more: &[usize], base: f64| {
        let time: f64 = group.iter().chain(more).map(|i| (took[*i] - base).max(0.0)).sum();
        group.len() + more.len() <= s.most && base + time <= limit
    };

    // What runs before main must keep its order among all files of a library. The code of a
    // group goes where the first such file of it is, so between that one and the last one
    // there must be none from outside.
    let starts = |i: usize| meaning.get(&i).is_none_or(|m| !m.starts.is_empty());
    let ranks: HashMap<usize, usize> = HashMap::from_iter({
        let mut by_step: BTreeMap<(usize, usize), Vec<(usize, usize)>> = BTreeMap::new();
        for (i, f) in files.iter().enumerate() {
            for (step, at) in uses[dir_of[i]].of.get(&f.out).into_iter().flatten().take(1) {
                by_step.entry((dir_of[i], *step)).or_default().push((*at, i));
            }
        }
        let mut ranks = Vec::new();
        for list in by_step.values_mut() {
            list.sort();
            ranks.extend(list.iter().filter(|x| starts(x.1)).enumerate().map(|(rank, x)| (x.1, rank)));
        }
        ranks
    });
    let ordered = |group: &[usize]| {
        let mut r: Vec<usize> = group.iter().filter_map(|i| ranks.get(i).copied()).collect();
        r.sort();
        r.windows(2).all(|w| w[1] == w[0] + 1)
    };

    let mut done: Vec<Vec<(Vec<usize>, Group)>> = kinds.iter().map(|_| Vec::new()).collect();
    // In a static library, such a file would also run in programs that only need another one
    // of its group.
    let alone_in_archive = |i: usize| starts(i) && place(i).unwrap().iter().any(|(step, _)| uses[dir_of[i]].archives.contains(step));
    let mut left: Vec<Vec<usize>> = kinds.iter().map(|k| k.iter().copied().filter(|i| meaning.contains_key(i) && !alone_in_archive(*i)).collect()).collect();
    *notes.entry("in a static library, and runs something before main").or_default() += wanted.iter().filter(|i| meaning.contains_key(i) && alone_in_archive(**i)).count();
    let mut refused: HashSet<Vec<usize>> = HashSet::new();
    let (mut tried, mut definitions) = (0, 0);
    for round in 0..8 {
        // Which groups to try: first the files side by side, later those that are left with
        // others, and those that are left added to groups that have room.
        let mut tries: Vec<(usize, Vec<usize>, Option<usize>)> = Vec::new();
        for (k, rest) in left.iter_mut().enumerate() {
            let base = base(&kinds[k]);
            if round > 0 {
                let mut n = 0;
                rest.retain(|i| {
                    for at in 0..done[k].len() {
                        let g = (at + n + round) % done[k].len();
                        let members = &done[k][g].0;
                        let mut new = members.clone();
                        new.push(*i);
                        new.sort_by_key(|i| place(*i).unwrap()[0].1);
                        if fits(members, &[*i], base) && ordered(&new) && !refused.contains(&new) && !tries.iter().any(|t| t.0 == k && t.2 == Some(g)) {
                            tries.push((k, new, Some(g)));
                            n += 1;
                            return false;
                        }
                    }
                    true
                });
            }
            let mut group: Vec<usize> = Vec::new();
            let mut single = Vec::new();
            // In later rounds, not the same neighbours again.
            let step = 1 + round * 2;
            let order: Vec<usize> = (0..step).flat_map(|o| rest.iter().copied().skip(o).step_by(step).collect::<Vec<_>>()).collect();
            for i in order {
                if !group.is_empty() && !fits(&group, &[i], base) {
                    if group.len() > 1 { tries.push((k, std::mem::take(&mut group), None)) } else { single.append(&mut group) }
                }
                group.push(i);
                if !ordered(&group) {
                    single.extend(group.pop());
                }
            }
            if group.len() > 1 { tries.push((k, group, None)) } else { single.append(&mut group) }
            *rest = single;
        }
        for t in &mut tries {
            t.1.sort_by_key(|i| place(*i).unwrap()[0].1);
        }
        tries.retain(|(k, g, into)| {
            let new = !refused.contains(g);
            if !new {
                left[*k].extend(g.iter().filter(|i| into.is_none_or(|at| !done[*k][at].0.contains(i))));
            }
            new
        });
        if tries.is_empty() {
            break;
        }
        // A failed try is tried again without those to blame, until the rest works.
        let mut work = tries;
        while !work.is_empty() {
            tried += work.len();
            let results = in_parallel(&work, s.jobs, |(_, g, _)| {
                let first = &files[g[0]];
                let list: Vec<(&str, &str)> = g.iter().map(|i| (files[*i].source.as_str(), sources[i].as_str())).collect();
                let text = text(&list);
                let tag = format!("{tmp}/g{}", g.iter().map(usize::to_string).collect::<Vec<_>>().join("-").chars().take(120).collect::<String>());
                let path = format!("{tag}.cpp");
                if let Err(e) = std::fs::write(&path, &text) {
                    return Err((format!("{path}: {e}"), Vec::new()));
                }
                let result = compile(&first.dir, &first.flags, &path, &tag);
                let _ = std::fs::remove_file(&path);
                match result {
                    Ok(mut c) => {
                        c.read.retain(|p| *p != path);
                        let differs = ir::compare(&g.iter().map(|i| &meaning[i]).collect::<Vec<_>>(), &c.meaning);
                        if differs.is_empty() {
                            Ok((text, c))
                        } else {
                            Err((differs[0].what.clone(), differs.iter().flat_map(|d| d.files.last().copied()).collect()))
                        }
                    }
                    Err(e) => {
                        let names: Vec<&str> = list.iter().map(|l| l.0).collect();
                        Err((e.lines().find(|l| l.contains("error: ")).unwrap_or("fails").to_string(), blamed(&e, &names)))
                    }
                }
            });
            let mut again = Vec::new();
            for ((k, g, into), result) in work.into_iter().zip(results) {
                match result {
                    Ok((text, c)) => {
                        definitions += c.meaning.defs.len();
                        let group = (g.clone(), Group { files: g, text, read: c.read });
                        match into {
                            Some(at) => done[k][at] = group,
                            None => done[k].push(group),
                        }
                    }
                    Err((why, bad)) => {
                        if std::env::var_os("ALLOY_VERBOSE").is_some() {
                            say(format!("  not together: {} files, {why}, blames {:?}", g.len(), bad.iter().collect::<std::collections::BTreeSet<_>>()));
                        }
                        refused.insert(g.clone());
                        if let Some(at) = into {
                            left[k].extend(g.iter().filter(|i| !done[k][at].0.contains(i)));
                            continue;
                        }
                        // If all or none are to blame, the first half stays.
                        let bad: HashSet<usize> = if bad.is_empty() || bad.len() >= g.len() { (g.len().div_ceil(2)..g.len()).collect() } else { bad.into_iter().collect() };
                        let (out, keep): (Vec<_>, Vec<_>) = g.iter().enumerate().partition(|(at, _)| bad.contains(at));
                        left[k].extend(out.iter().map(|x| *x.1));
                        let keep: Vec<usize> = keep.iter().map(|x| *x.1).collect();
                        if keep.len() > 1 && !refused.contains(&keep) { again.push((k, keep, None)) } else { left[k].extend(keep) }
                    }
                }
            }
            work = again;
        }
        let (n, g): (usize, usize) = done.iter().flatten().fold((0, 0), |a, d| (a.0 + d.0.len(), a.1 + 1));
        say(format!("round {}: {n} files in {g} groups, {} left", round + 1, left.iter().map(Vec::len).sum::<usize>()));
    }
    *notes.entry("clash with every other file that was tried").or_default() += left.iter().map(Vec::len).sum::<usize>();

    let mut groups = Vec::new();
    for (members, mut g) in done.into_iter().flatten() {
        // Files that were taken out can leave a gap between the others.
        if !ordered(&members) {
            *notes.entry("would change what runs first").or_default() += members.len();
            continue;
        }
        if let Some(first) = members.iter().filter(|i| ranks.contains_key(i)).min_by_key(|i| ranks[i]) {
            let lead = g.files.iter().position(|i| i == first).unwrap();
            let first = g.files.remove(lead);
            g.files.insert(0, first);
        }
        groups.push(g);
    }
    Ok(Learned { groups, tried, notes, definitions })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blames_the_right_file() {
        let sources = ["/s/a.cpp", "/s/b.cpp", "/s/c.cpp"];
        let text = "In file included from /tmp/g.cpp:2:\n/s/b.cpp:4:12: error: redefinition of 'x'\n/s/a.cpp:3:12: note: previous definition is here\n\
                    In file included from /tmp/g.cpp:3:\nIn file included from /s/c.cpp:1:\n/usr/include/h.h:7:1: error: reference to 'y' is ambiguous\n";
        assert_eq!(blamed(text, &sources), [1, 2]);
        assert!(blamed("/s/a.cpp:1:1: warning: unused\n", &sources).is_empty());
    }

    #[test]
    fn macros_end_with_their_file() {
        let t = text(&[("/a.cpp", "#define X 1\n #  define F(a) a\n#define X 2\n"), ("/b.cpp", "")]);
        assert_eq!(t, "#include \"/a.cpp\"\n#undef F\n#undef X\n#include \"/b.cpp\"\n");
    }

    #[test]
    fn joins_paths() {
        assert_eq!(join("/b/d", "../x/./y.h"), "/b/x/y.h");
        assert_eq!(join("/b", "/a//c"), "/a/c");
    }
}
