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
    /// How many jobs the builds will have.
    pub build_jobs: usize,
    /// How long one group may take, in seconds. Otherwise, what suits the build best.
    pub limit: Option<f64>,
    /// Say why groups are refused.
    pub explain: bool,
}

pub struct Group {
    /// In the order in which they are compiled, which is that of the link step.
    pub files: Vec<usize>,
    /// The one whose compile makes the code of all, and whose object gets it. It's only a
    /// mark: nothing moves, because in another order the code could be different.
    pub lead: usize,
    /// What was compiled for the check.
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

/// The line that fits the points best, without a negative part: `(a, b)` for `y = a + b x`.
fn line(points: &[(f64, f64)]) -> (f64, f64) {
    let n = points.len().max(1) as f64;
    let (x, y) = (points.iter().map(|p| p.0).sum::<f64>() / n, points.iter().map(|p| p.1).sum::<f64>() / n);
    let (over, under) = points.iter().fold((0.0, 0.0), |a, p| (a.0 + (p.0 - x) * (p.1 - y), a.1 + (p.0 - x) * (p.0 - x)));
    let slope = if under > 0.0 { (over / under).clamp(0.0, if x > 0.0 { y / x } else { 0.0 }) } else { 0.0 };
    (y - slope * x, slope)
}

/// How long tasks take that start in this order, with some of them at once.
fn span<'a>(tasks: impl Iterator<Item = &'a f64>, jobs: usize) -> f64 {
    let mut free = vec![0.0; jobs.max(1)];
    for t in tasks {
        *free.iter_mut().min_by(|a: &&mut f64, b| a.total_cmp(b)).unwrap() += t;
    }
    free.into_iter().fold(0.0, f64::max)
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

/// The name by which a group includes a source. The group's own file is somewhere else, so
/// a name like `../a.cpp` needs the directory in front that the compiler runs in.
pub fn included(dir: &str, source: &str) -> String {
    if source.starts_with('/') { source.into() } else { format!("{dir}/{source}") }
}

/// The option that takes this directory away again, so that `__FILE__` is as always.
pub fn as_always<'a>(dir: &str, mut sources: impl Iterator<Item = &'a str>) -> Option<String> {
    sources.any(|s| !s.starts_with('/')).then(|| format!("-fmacro-prefix-map={dir}/="))
}

/// The text of a group, from the names and contents of its sources. Macros that a file
/// defines for itself must not reach the next one.
pub fn text(dir: &str, sources: &[(&str, &str)]) -> String {
    let mut out = String::new();
    for (path, contents) in sources {
        out += &format!("#include \"{}\"\n", included(dir, path));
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
fn code(dir: &str, flags: &[String], source: &str, tag: &str) -> Result<(Vec<u8>, Vec<String>), String> {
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
    Ok((run.stdout, read))
}

fn compile(dir: &str, flags: &[String], source: &str, tag: &str) -> Result<Compiled, String> {
    code(dir, flags, source, tag).map(|(text, read)| Compiled { meaning: ir::read(&text), read })
}

/// The first line in which a name differs between a file and its group.
fn explain(file: &[u8], group: &[u8], name: &str) -> String {
    let (a, b) = (ir::show(file, name).join("\n"), ir::show(group, name).join("\n"));
    let cut = |l: Option<&str>| l.unwrap_or("(nothing)").chars().take(700).collect::<String>();
    match a.lines().zip(b.lines()).find(|(x, y)| x != y) {
        Some((x, y)) => format!("\n      alone: {}\n      group: {}", cut(Some(x)), cut(Some(y))),
        None => format!("\n      alone: {} lines, group: {} lines", a.lines().count(), b.lines().count()),
    }
}

/// Does this object, which alloy can't look into, run something before main? It may be made
/// from C, or with options that alloy leaves alone.
fn runs_early(object: &str) -> bool {
    let has = |data: &[u8], name: &[u8]| data.windows(name.len()).any(|w| w == name);
    // The names of its sections are in it as they are.
    !std::fs::read(object).is_ok_and(|o| o.starts_with(b"\x7fELF") && !has(&o, b"init_array") && !has(&o, b".ctors"))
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
    let mut sources: HashMap<usize, String> = HashMap::new();
    for i in meaning.keys() {
        let path = join(&files[*i].dir, &files[*i].source);
        let text = std::fs::read(&path).map_err(|e| format!("{path}: {e}"))?;
        sources.insert(*i, String::from_utf8_lossy(&text).into_owned());
    }

    let total: f64 = took.iter().sum();
    // A compile reads headers, which takes about as long for each file, and then works on the
    // code, which takes as long as there is much. Both can be told from the files alone. A
    // group reads the headers once, and has each inline function once.
    let size = |i: usize| meaning.get(&i).map_or(0.0, |m| m.sizes.values().map(|s| *s as f64).sum());
    let (fixed, per_byte) = line(&wanted.iter().filter(|i| meaning.contains_key(i)).map(|i| (size(*i), took[*i])).collect::<Vec<_>>());
    let expect = |group: &[usize]| {
        let mut all: HashMap<&str, u32> = HashMap::new();
        for (name, size) in group.iter().flat_map(|i| &meaning[i].sizes) {
            all.entry(name).and_modify(|s| *s = (*s).max(*size)).or_insert(*size);
        }
        // Own headers of each file come on top.
        fixed * (1.0 + 0.1 * (group.len() - 1) as f64) + per_byte * all.values().map(|s| *s as f64).sum::<f64>()
    };
    // Large groups save the most work, but one that takes too long leaves the other processors
    // idle at the end. So try out what each limit would mean for a whole build. The builds of
    // a package, such as those for 32 and 64 bit, run one after another.
    let build = |dir: usize, limit: f64| {
        let mut tasks: Vec<(usize, f64)> = (0..files.len()).filter(|i| dir_of[*i] == dir && !meaning.contains_key(i)).map(|i| (i, took[i])).collect();
        for kind in kinds.iter().filter(|k| dir_of[k[0]] == dir) {
            let mut group: Vec<usize> = Vec::new();
            let (mut all, mut sum, mut time): (HashMap<&str, u32>, f64, f64) = (HashMap::new(), 0.0, 0.0);
            for i in kind.iter().copied().filter(|i| meaning.contains_key(i)) {
                loop {
                    let mut more = 0.0;
                    for (name, size) in &meaning[&i].sizes {
                        let known = all.entry(name).or_default();
                        more += size.saturating_sub(*known) as f64;
                        *known = (*known).max(*size);
                    }
                    let new = fixed * (1.0 + 0.1 * group.len() as f64) + per_byte * (sum + more);
                    if group.is_empty() || group.len() < s.most && new <= limit {
                        (sum, time) = (sum + more, if group.is_empty() { took[i] } else { new });
                        group.push(i);
                        break;
                    }
                    tasks.push((group[0], time));
                    group.clear();
                    all.clear();
                    sum = 0.0;
                }
            }
            tasks.extend(group.first().map(|i| (*i, time)));
        }
        tasks.sort_by_key(|t| t.0);
        let times: Vec<f64> = tasks.iter().map(|t| t.1).collect();
        // Which end Ninja starts from isn't known here.
        (span(times.iter(), s.build_jobs) + span(times.iter().rev(), s.build_jobs)) / 2.0
    };
    let mut limits = Vec::new();
    for dir in 0..uses.len() {
        let all: f64 = (0..files.len()).filter(|i| dir_of[*i] == dir).map(|i| took[i]).sum();
        let choices: Vec<f64> = (0..20).map(|n| all / 1.4f64.powi(n)).collect();
        let best = in_parallel(&choices, s.jobs, |l| (build(dir, *l), *l)).into_iter().min_by(|a, b| a.0.total_cmp(&b.0)).unwrap_or_default();
        limits.push(s.limit.unwrap_or(best.1));
        if s.limit.is_none() && all > 0.0 {
            say(format!("with {} jobs, groups of up to {:.1} s suit best: {:.1} s for all, and {:.1} s without groups", s.build_jobs, best.1, best.0, build(dir, 0.0)));
        }
    }
    let fits = |group: &[usize]| group.len() <= s.most && expect(group) <= limits[dir_of[group[0]]];

    let starts = |i: usize| meaning.get(&i).is_none_or(|m| !m.starts.is_empty());
    // For each link step, the places of the objects that run something before main.
    let mut early: HashMap<(usize, usize), Vec<usize>> = HashMap::new();
    // If Ninja lists one twice, the first counts, as above.
    let compiled: HashMap<(usize, &str), usize> = files.iter().enumerate().rev().map(|(i, f)| ((dir_of[i], f.out.as_str()), i)).collect();
    let objects: Vec<(usize, &String)> = (0..uses.len()).flat_map(|d| uses[d].of.keys().map(move |o| (d, o))).collect();
    let paths: Vec<Option<&str>> = (0..uses.len()).map(|d| (0..files.len()).find(|i| dir_of[*i] == d).map(|i| files[i].dir.as_str())).collect();
    let runs = in_parallel(&objects, s.jobs, |(d, o)| match compiled.get(&(*d, o.as_str())) {
        Some(i) if meaning.contains_key(i) => starts(*i),
        _ => paths[*d].is_some_and(|p| runs_early(&join(p, o))),
    });
    for (d, o) in objects.iter().zip(runs).filter(|(_, r)| *r).map(|(o, _)| *o) {
        uses[d].of[o].iter().filter(|(step, _)| !uses[d].names.contains(step)).for_each(|(step, at)| early.entry((d, *step)).or_default().push(*at));
    }
    early.values_mut().for_each(|l| l.sort());
    // Who can lead a group, if anyone. Two things must stay as they are without groups:
    //
    // What runs before main must keep its order among all files of a library. So no such file
    // from outside may be between those of the group, nor between them and the leader. The next
    // file outside can be in a group too, and its code can move as well. So all only move in one
    // direction: from the first such file on, and never past the next one outside.
    //
    // And the compile of the leader reads the files of all, so it must only start once all is
    // there that the compiles of the others wait for: sources and headers that the build makes.
    let lead = |group: &[usize]| -> Option<usize> {
        let mut group = group.to_vec();
        group.sort_by_key(|i| place(*i).unwrap()[0].1);
        let dir = dir_of[group[0]];
        let mut between = Vec::new();
        for (n, (step, _)) in place(group[0]).unwrap().iter().enumerate() {
            let Some(list) = early.get(&(dir, *step)) else { continue };
            let ranks: Vec<usize> = group.iter().filter(|i| starts(**i)).map(|i| list.binary_search(&place(*i).unwrap()[n].1).unwrap()).collect();
            if ranks.windows(2).any(|w| w[1] != w[0] + 1) {
                return None;
            }
            if let (Some(a), Some(b)) = (ranks.first(), ranks.last()) {
                between.push((n, list[*a], list.get(b + 1).copied().unwrap_or(usize::MAX)));
            }
        }
        let can = |l: usize| between.iter().all(|(n, first, next)| (*first..*next).contains(&place(l).unwrap()[*n].1)) && group.iter().all(|i| uses[dir].waits_as_long(&files[l].out, &files[*i].out));
        group.iter().copied().find(|l| can(*l))
    };

    let mut done: Vec<Vec<(Vec<usize>, Group)>> = kinds.iter().map(|_| Vec::new()).collect();
    // In a static library, such a file would also run in programs that only need another one
    // of its group.
    let alone_in_archive = |i: usize| starts(i) && place(i).unwrap().iter().any(|(step, _)| uses[dir_of[i]].archives.contains(step));
    let mut left: Vec<Vec<usize>> = kinds.iter().map(|k| k.iter().copied().filter(|i| meaning.contains_key(i) && !alone_in_archive(*i)).collect()).collect();
    *notes.entry("in a static library, and runs something before main").or_default() += wanted.iter().filter(|i| meaning.contains_key(i) && alone_in_archive(**i)).count();
    let mut refused: HashSet<Vec<usize>> = HashSet::new();
    let (mut tried, mut definitions) = (0, 0);
    let (mut grouped, mut idle) = (0, 0);
    for round in 0..8 {
        // Which groups to try: first the files side by side, later those that are left with
        // others, and those that are left added to groups that have room.
        let mut tries: Vec<(usize, Vec<usize>, Option<usize>)> = Vec::new();
        for (k, rest) in left.iter_mut().enumerate() {
            if round > 0 {
                let mut n = 0;
                rest.retain(|i| {
                    for at in 0..done[k].len() {
                        let g = (at + n + round) % done[k].len();
                        let members = &done[k][g].0;
                        let mut new = members.clone();
                        new.push(*i);
                        new.sort_by_key(|i| place(*i).unwrap()[0].1);
                        if lead(&new).is_some() && fits(&new) && !refused.contains(&new) && !tries.iter().any(|t| t.0 == k && t.2 == Some(g)) {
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
                group.push(i);
                if lead(&group).is_none() {
                    single.extend(group.pop());
                } else if !fits(&group) {
                    group.pop();
                    if group.len() > 1 { tries.push((k, std::mem::take(&mut group), None)) } else { single.append(&mut group) }
                    group.push(i);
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
                let text = text(&first.dir, &list);
                let mut flags = first.flags.clone();
                flags.extend(as_always(&first.dir, list.iter().map(|l| l.0)));
                let tag = format!("{tmp}/g{}", g.iter().map(usize::to_string).collect::<Vec<_>>().join("-").chars().take(120).collect::<String>());
                let path = format!("{tag}.cpp");
                if let Err(e) = std::fs::write(&path, &text) {
                    return Err((format!("{path}: {e}"), Vec::new()));
                }
                let result = compile(&first.dir, &flags, &path, &tag);
                let why = |d: &ir::Difference| {
                    let name = d.what.split(": ").next().unwrap_or("");
                    let Some(file) = d.files.last().filter(|_| s.explain).map(|f| &files[g[*f]]) else { return d.what.clone() };
                    let both = code(&file.dir, &file.flags, &file.source, &tag).and_then(|a| Ok((a, code(&first.dir, &flags, &path, &tag)?)));
                    both.map_or_else(|e| e, |(a, b)| format!("{}{}", d.what, explain(&a.0, &b.0, name)))
                };
                let result = match result {
                    Ok(mut c) => {
                        c.read.retain(|p| *p != path);
                        let differs = ir::compare(&g.iter().map(|i| &meaning[i]).collect::<Vec<_>>(), &c.meaning);
                        if differs.is_empty() {
                            Ok((text, c))
                        } else {
                            Err((why(&differs[0]), differs.iter().flat_map(|d| d.files.last().copied()).collect()))
                        }
                    }
                    Err(e) => {
                        let names: Vec<String> = list.iter().map(|l| included(&first.dir, l.0)).collect();
                        let names: Vec<&str> = names.iter().map(String::as_str).collect();
                        Err((e.lines().find(|l| l.contains("error: ")).unwrap_or("fails").to_string(), blamed(&e, &names)))
                    }
                };
                let _ = std::fs::remove_file(&path);
                result
            });
            let mut again = Vec::new();
            for ((k, g, into), result) in work.into_iter().zip(results) {
                match result {
                    Ok((text, c)) => {
                        let Some(lead) = lead(&g) else { unreachable!("only groups that someone can lead are tried") };
                        definitions += c.meaning.defs.len();
                        let group = (g.clone(), Group { files: g, lead, text, read: c.read });
                        match into {
                            Some(at) => done[k][at] = group,
                            None => done[k].push(group),
                        }
                    }
                    Err((why, bad)) => {
                        if s.explain {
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
                        if keep.len() > 1 && !refused.contains(&keep) && lead(&keep).is_some() { again.push((k, keep, None)) } else { left[k].extend(keep) }
                    }
                }
            }
            work = again;
        }
        let (n, g): (usize, usize) = done.iter().flatten().fold((0, 0), |a, d| (a.0 + d.0.len(), a.1 + 1));
        say(format!("round {}: {n} files in {g} groups, {} left", round + 1, left.iter().map(Vec::len).sum::<usize>()));
        // What two rounds could not place, others will hardly place either.
        idle = if n > grouped { 0 } else { idle + 1 };
        grouped = n;
        if idle == 2 {
            break;
        }
    }
    for i in left.iter().flatten() {
        let tried = refused.iter().any(|g| g.contains(i));
        *notes.entry(if tried { "clash with every other file that was tried" } else { "would make a group take too long, run in another order, or have to wait for files that the build makes" }).or_default() += 1;
    }
    let times: Vec<f64> = done.iter().flatten().map(|d| expect(&d.0)).collect();
    say(format!("expects up to {:.1} s for a group, and {:.0} s of work instead of {total:.0} s", times.iter().copied().fold(0.0, f64::max), total - done.iter().flatten().flat_map(|d| &d.0).map(|i| took[*i]).sum::<f64>() + times.iter().sum::<f64>()));

    let groups = done.into_iter().flatten().map(|d| d.1).collect();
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
        let t = text("/", &[("/a.cpp", "#define X 1\n #  define F(a) a\n#define X 2\n"), ("/b.cpp", "")]);
        assert_eq!(t, "#include \"/a.cpp\"\n#undef F\n#undef X\n#include \"/b.cpp\"\n");
    }

    #[test]
    fn adds_up_what_runs_at_once() {
        assert_eq!(span([1.0, 1.0, 1.0, 3.0].iter(), 2), 4.0);
        assert_eq!(span([3.0, 1.0, 1.0, 1.0].iter(), 2), 3.0);
        assert_eq!(span([].iter(), 2), 0.0);
    }

    #[test]
    fn finds_the_line() {
        let (a, b) = line(&[(0.0, 1.0), (1.0, 3.0), (2.0, 5.0)]);
        assert!((a - 1.0).abs() < 1e-9 && (b - 2.0).abs() < 1e-9);
        assert_eq!(line(&[(1.0, 4.0), (1.0, 2.0)]), (3.0, 0.0));
        assert_eq!(line(&[(1.0, 4.0), (3.0, 2.0)]), (3.0, 0.0)); // more code can't be faster
    }

    #[test]
    fn includes_relative_names_from_the_build_directory() {
        assert_eq!(text("/b", &[("../a.cpp", "# define X 1\n"), ("/c.cpp", "")]), "#include \"/b/../a.cpp\"\n#undef X\n#include \"/c.cpp\"\n");
        assert_eq!(as_always("/b", ["../a.cpp", "/c.cpp"].into_iter()).as_deref(), Some("-fmacro-prefix-map=/b/="));
        assert_eq!(as_always("/b", ["/a.cpp", "/c.cpp"].into_iter()), None);
    }

    #[test]
    fn joins_paths() {
        assert_eq!(join("/b/d", "../x/./y.h"), "/b/x/y.h");
        assert_eq!(join("/b", "/a//c"), "/a/c");
    }
}
